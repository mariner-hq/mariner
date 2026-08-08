//! Metadata override endpoints (MAR-012) — read, apply, and clear the manual
//! per-field overrides that layer on top of provider metadata.
//!
//! Field-name and value-shape validation happens in the repository
//! (`OVERRIDE_FIELDS`, integer checks for `year`/`runtime`) and surfaces as
//! 422 via `InvalidFieldName` / `InvalidFieldValue`.

use crate::error::ApiError;
use crate::middleware::AuthUser;
use crate::routes::dto::{MetadataDetailResponse, OverrideResponse};
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use mariner_core::domain::ItemId;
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
        auth.user.max_content_rating.as_deref(),
        auth.pin_override_active,
    );
    let detail = service
        .get(ItemId::parse_str(&id)?, restriction.as_ref())
        .await?;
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
    let restriction = ContentRestriction::for_session(
        auth.is_admin(),
        auth.user.max_content_rating.as_deref(),
        auth.pin_override_active,
    );
    let override_row = service
        .apply(
            ItemId::parse_str(&id)?,
            &body.field_name,
            &body.value,
            restriction.as_ref(),
        )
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
    let restriction = ContentRestriction::for_session(
        auth.is_admin(),
        auth.user.max_content_rating.as_deref(),
        auth.pin_override_active,
    );
    service
        .clear(
            ItemId::parse_str(&id)?,
            &body.field_name,
            restriction.as_ref(),
        )
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_helpers::authenticated_test_state;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use http_body_util::BodyExt;
    use mariner_core::models::library::{insert, LibraryType, NewLibrary};
    use mariner_core::models::media_item::{self, NewMediaItem};
    use mariner_core::models::media_metadata::{self, NewMediaMetadata};
    use mariner_core::test_support::{now_secs, test_pool};
    use sqlx::SqlitePool;
    use tower::util::ServiceExt;

    async fn body_json(response: axum::response::Response) -> serde_json::Value {
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        serde_json::from_slice(&bytes).unwrap()
    }

    async fn seed_item_with_metadata(pool: &SqlitePool) -> (String, String) {
        let t = now_secs();
        let lib = insert(
            pool,
            &NewLibrary {
                name: "Movies".to_owned(),
                r#type: LibraryType::Movie,
                path: String::new(),
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("seed library");
        let item = media_item::insert(
            pool,
            &NewMediaItem::builder()
                .library_id(lib.id.clone())
                .path("/movies/example_title.mkv".to_owned())
                .size(1_000)
                .mtime(t)
                .season_id(None)
                .episode_number(None)
                .album_id(None)
                .track_number(None)
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("valid NewMediaItem"),
        )
        .await
        .expect("seed item");
        media_metadata::insert(
            pool,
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
        let pool = test_pool().await;
        let (_, item_id) = seed_item_with_metadata(&pool).await;

        let state = crate::AppState::new(pool, None);
        let user = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .expect("register admin");
        let token = state
            .auth_service
            .create_session(user.id)
            .await
            .expect("create session");
        let app = router().with_state(state);

        // Apply an override.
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

        // GET returns provider row + the override row.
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

        // Clear the override.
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
        let pool = test_pool().await;
        let (_, item_id) = seed_item_with_metadata(&pool).await;

        let state = crate::AppState::new(pool, None);
        let user = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .expect("register admin");
        let token = state
            .auth_service
            .create_session(user.id)
            .await
            .expect("create session");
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
        let (state, token) = authenticated_test_state().await;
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
