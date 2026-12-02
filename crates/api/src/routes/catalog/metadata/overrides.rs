//! Metadata override endpoints — read, apply, and clear the manual
//! per-field overrides that layer on top of provider metadata.
//!
//! Field-name and value-shape validation happens in the repository
//! (`OVERRIDE_FIELDS`, integer checks for `year`/`runtime`) and surfaces as
//! 422 via `InvalidFieldName` / `InvalidFieldValue`.

use crate::error::ApiError;
use crate::middleware::{AuthUser, require_admin};
use crate::routes::dto::{MetadataDetailResponse, OverrideResponse};
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use mariner_core::ItemId;
use mariner_core::parental::ContentRestriction;
use mariner_core::services::OverrideService;
use serde::Deserialize;

// Used in #[utoipa::path] — not referenced in non-macro Rust code.
#[allow(unused_imports)]
use crate::error::ErrorBody;

/// Request body for applying a manual override (PUT).
#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct ApplyOverrideRequest {
    /// One of the supported override fields (title, year, overview, runtime, poster_url).
    pub field_name: String,
    /// The value to override with; `year`/`runtime` must be integers.
    pub value: String,
}

/// Request body for clearing a manual override (DELETE).
#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct ClearOverrideRequest {
    /// One of the supported override fields (title, year, overview, runtime, poster_url).
    pub field_name: String,
}

/// Routes for the item metadata-override resource.
pub fn router() -> Router<crate::AppState> {
    Router::new().route(
        "/api/v1/items/:id/metadata",
        get(get_metadata).put(apply_override).delete(clear_override),
    )
}

/// Get an item's raw provider metadata row plus every manual override.
///
/// The effective (merged) view lives on `GET /items/{id}` — this endpoint is
/// the raw override view for editing UIs.
#[utoipa::path(
    get,
    path = "/api/v1/items/{id}/metadata",
    params(("id" = String, Path, description = "Media item id")),
    responses(
        (status = 200, description = "Provider metadata row and override rows", body = MetadataDetailResponse),
        (status = 404, description = "Item not found", body = ErrorBody),
        (status = 422, description = "Invalid id", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "metadata"
)]
pub async fn get_metadata(
    State(service): State<OverrideService>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<Json<MetadataDetailResponse>, ApiError> {
    let restriction = ContentRestriction::for_session(
        auth.is_admin(),
        auth.profile.max_content_rating.as_deref(),
        auth.pin_override_active,
    );
    let item_id = ItemId::parse_str(&id)?;
    mariner_core::services::access::assert_item_grant(
        service.pool(),
        item_id.clone(),
        auth.is_admin(),
        &auth.id(),
    )
    .await?;
    let detail = service.get(item_id, restriction.as_ref()).await?;
    Ok(Json(MetadataDetailResponse::from_detail(&detail)))
}

/// Apply (create or update) a manual metadata override for one field.
#[utoipa::path(
    put,
    path = "/api/v1/items/{id}/metadata",
    params(("id" = String, Path, description = "Media item id")),
    request_body = ApplyOverrideRequest,
    responses(
        (status = 200, description = "Override applied", body = OverrideResponse),
        (status = 404, description = "Item not found", body = ErrorBody),
        (status = 403, description = "Forbidden — admin only", body = ErrorBody),
        (status = 422, description = "Invalid field name or value", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "metadata"
)]
pub async fn apply_override(
    State(service): State<OverrideService>,
    auth: AuthUser,
    Path(id): Path<String>,
    Json(body): Json<ApplyOverrideRequest>,
) -> Result<Json<OverrideResponse>, ApiError> {
    require_admin(&auth)?;
    let restriction = ContentRestriction::for_session(
        auth.is_admin(),
        auth.profile.max_content_rating.as_deref(),
        auth.pin_override_active,
    );
    let item_id = ItemId::parse_str(&id)?;
    mariner_core::services::access::assert_item_grant(
        service.pool(),
        item_id.clone(),
        auth.is_admin(),
        &auth.id(),
    )
    .await?;
    let override_row = service
        .apply(item_id, &body.field_name, &body.value, restriction.as_ref())
        .await?;
    Ok(Json(OverrideResponse::from_override(&override_row)))
}

/// Clear (revert) a manual metadata override for one field, falling back to
/// the provider value. Idempotent.
#[utoipa::path(
    delete,
    path = "/api/v1/items/{id}/metadata",
    params(("id" = String, Path, description = "Media item id")),
    request_body = ClearOverrideRequest,
    responses(
        (status = 204, description = "Override cleared (or was not set)"),
        (status = 404, description = "Item not found", body = ErrorBody),
        (status = 403, description = "Forbidden — admin only", body = ErrorBody),
        (status = 422, description = "Invalid field name", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "metadata"
)]
pub async fn clear_override(
    State(service): State<OverrideService>,
    auth: AuthUser,
    Path(id): Path<String>,
    Json(body): Json<ClearOverrideRequest>,
) -> Result<StatusCode, ApiError> {
    require_admin(&auth)?;
    let restriction = ContentRestriction::for_session(
        auth.is_admin(),
        auth.profile.max_content_rating.as_deref(),
        auth.pin_override_active,
    );
    let item_id = ItemId::parse_str(&id)?;
    mariner_core::services::access::assert_item_grant(
        service.pool(),
        item_id.clone(),
        auth.is_admin(),
        &auth.id(),
    )
    .await?;
    service
        .clear(item_id, &body.field_name, restriction.as_ref())
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_helpers::authenticated_test_state;
    use crate::test_helpers::body_json;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use mariner_core::LibraryType;
    use mariner_core::test_support::{now_secs, seed_library, seed_media_item};
    use mariner_core::write_actor::WriteActorHandle;

    /// A standard user without a grant for the item's library gets the same
    /// 404 as a missing item — metadata reads/writes are not a grant oracle.
    #[tokio::test]
    async fn metadata_for_ungranted_library_returns_404() {
        let (state, _admin_token, db) = authenticated_test_state().await;
        let lib = seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;
        let item = seed_media_item(&db.handle, &lib.id, "/m/a.mkv").await;

        let viewer = state
            .user_service
            .create_user("viewer", "password", None, false)
            .await
            .expect("create standard user");
        let token = state
            .auth_service
            .create_session(viewer.id)
            .await
            .expect("create session");

        let app = router().with_state(state);
        let req = Request::builder()
            .uri(format!("/api/v1/items/{}/metadata", item.id))
            .header("cookie", format!("mariner_session={token}"))
            .body(Body::empty())
            .unwrap();
        let res = app.oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
    }
    use mariner_core::NewMediaMetadata;
    use sqlx::SqlitePool;
    use tower::util::ServiceExt;

    async fn seed_item_with_metadata(
        handle: &WriteActorHandle,
        _pool: &SqlitePool,
    ) -> (String, String) {
        let t = now_secs();
        let lib =
            mariner_core::test_support::seed_library(handle, "Movies", LibraryType::Movie, "")
                .await;
        let item = mariner_core::test_support::seed_media_item_with(
            handle,
            &lib.id,
            "/movies/example_title.mkv",
            mariner_core::test_support::SeedMediaItemOptions {
                size: 1_000,
                ..Default::default()
            },
        )
        .await;
        mariner_core::test_support::insert_media_metadata(
            handle,
            &NewMediaMetadata::builder()
                .media_item_id(item.id.clone())
                .title("Example Title".to_owned())
                .year(Some(2010))
                .runtime(Some(148))
                .overview(None)
                .poster_url(None)
                .provider_id(Some("tmdb-27205".to_owned()))
                .provider(Some("tmdb".to_owned()))
                .release_date(None)
                .vote_average(None)
                .vote_count(None)
                .content_rating(None)
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("valid NewMediaMetadata"),
        )
        .await
        .expect("seed metadata");
        (lib.id.to_string(), item.id.to_string())
    }

    #[tokio::test]
    async fn apply_override_and_read_metadata() {
        let (state, token, _db) = authenticated_test_state().await;
        let (_, item_id) = seed_item_with_metadata(&_db.handle, &_db.pool).await;
        let app = router().with_state(state);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/v1/items/{item_id}/metadata"))
                    .header("content-type", "application/json")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::from(
                        r#"{"field_name":"title","value":"Example Title (Director's Cut)"}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["field_name"], "title");
        assert_eq!(body["override_value"], "Example Title (Director's Cut)");

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/items/{item_id}/metadata"))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["provider"]["title"], "Example Title");
        assert_eq!(body["overrides"].as_array().unwrap().len(), 1);
        assert_eq!(body["overrides"][0]["field_name"], "title");

        let res = app
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri(format!("/api/v1/items/{item_id}/metadata"))
                    .header("content-type", "application/json")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::from(r#"{"field_name":"title"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NO_CONTENT);
    }

    #[tokio::test]
    async fn apply_override_rejects_invalid_field_and_value() {
        let (state, token, _db) = authenticated_test_state().await;
        let (_, item_id) = seed_item_with_metadata(&_db.handle, &_db.pool).await;
        let app = router().with_state(state);

        // Unknown field → 422.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/v1/items/{item_id}/metadata"))
                    .header("content-type", "application/json")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::from(r#"{"field_name":"bogus","value":"x"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);

        // Non-integer year → 422.
        let res = app
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/v1/items/{item_id}/metadata"))
                    .header("content-type", "application/json")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::from(r#"{"field_name":"year","value":"not-a-year"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    }

    #[tokio::test]
    async fn metadata_endpoints_return_404_for_nonexistent_item() {
        let (state, token, _db) = authenticated_test_state().await;
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/items/00000000-0000-4000-8000-000000000000/metadata")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
    }
}
