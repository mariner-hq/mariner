//! Trickplay scrubbing thumbnails endpoints.
//!
//! Serves the per-frame manifest and sprite sheet JPEG for seek-bar
//! thumbnail previews. Generation is on-demand + the manual admin pass (the
//! worker pool); items without generated data return 404 and kick off
//! background generation for the next request.

use crate::error::ApiError;
use crate::middleware::{require_admin, AuthUser};
use crate::routes::dto::{TrickplayManifestResponse, TrickplayStatusResponse};
use axum::extract::{Path, State};
use axum::http::{header, StatusCode};
use axum::response::Response;
use axum::routing::get;
use axum::{Json, Router};
use mariner_core::parental::ContentRestriction;
use mariner_core::services::{TrickplayService, TrickplayWorkerPool};
use mariner_core::ItemId;
use mariner_core::TrickplayServiceError;

#[allow(unused_imports)]
use crate::error::ErrorBody;

/// Register trickplay routes under `/api/v1/items/:id/trickplay`.
pub fn router() -> Router<crate::AppState> {
    Router::new()
        .route("/api/v1/items/:id/trickplay", get(get_trickplay_manifest))
        .route(
            "/api/v1/items/:id/trickplay/sprite.jpg",
            get(get_trickplay_sprite),
        )
        .route(
            "/api/v1/libraries/:id/trickplay-status",
            get(get_trickplay_status),
        )
}

/// `GET /api/v1/items/{item_id}/trickplay`
///
/// Returns the trickplay manifest: sprite URL, grid dimensions, and per-frame
/// timestamp→position mapping. Returns 404 if trickplay data has not been
/// generated for this item, 503 if trickplay is not configured.
#[utoipa::path(
    get,
    path = "/api/v1/items/{item_id}/trickplay",
    params(("item_id" = String, Path, description = "Media item id")),
    responses(
        (status = 200, description = "Trickplay manifest", body = TrickplayManifestResponse),
        (status = 404, description = "Trickplay data not found", body = ErrorBody),
        (status = 422, description = "Invalid id", body = ErrorBody),
        (status = 503, description = "Trickplay not configured", body = ErrorBody),
    ),
    tag = "items"
)]
async fn get_trickplay_manifest(
    State(service): State<Option<TrickplayService>>,
    Path(item_id): Path<String>,
    auth: AuthUser,
) -> Result<Json<TrickplayManifestResponse>, ApiError> {
    let service = service.ok_or_else(|| {
        ApiError::ServiceUnavailable(
            "trickplay thumbnail generation is not configured on this server".into(),
        )
    })?;
    let item_id = ItemId::parse_str(&item_id)?;

    // Library-grant gate first (H3/iDOR): an ungranted caller must not reach
    // the self-heal enqueue below (which would spawn whole-file ffmpeg work).
    mariner_core::services::access::assert_item_grant(
        service.pool(),
        item_id.clone(),
        auth.is_admin(),
        &auth.id(),
    )
    .await?;

    // Enforce content restrictions.
    let restriction = ContentRestriction::for_session(
        auth.is_admin(),
        auth.profile.max_content_rating.as_deref(),
        auth.pin_override_active,
    );
    mariner_core::services::parental::assert_item_viewable(
        service.pool(),
        restriction.as_ref(),
        item_id.clone(),
    )
    .await?;

    let data = match service.get_metadata(item_id.clone()).await {
        Ok(d) => d,
        Err(e) => {
            // Self-healing: if data wasn't generated during enrichment,
            // kick off background generation so the next request succeeds.
            if matches!(e, TrickplayServiceError::TrickplayNotFound(_)) {
                service.generate_on_demand(item_id.clone()).await;
            }
            return Err(e.into());
        }
    };
    let response = TrickplayManifestResponse::from_trickplay_data(item_id, &data);
    Ok(Json(response))
}

/// `GET /api/v1/items/{item_id}/trickplay/sprite.jpg`
///
/// Serves the trickplay sprite sheet JPEG with `Cache-Control: public,
/// max-age=86400`. Returns 404 if no sprite has been generated.
#[utoipa::path(
    get,
    path = "/api/v1/items/{item_id}/trickplay/sprite.jpg",
    params(("item_id" = String, Path, description = "Media item id")),
    responses(
        (status = 200, description = "Sprite sheet JPEG", content_type = "image/jpeg"),
        (status = 404, description = "Trickplay data not found", body = ErrorBody),
        (status = 422, description = "Invalid id", body = ErrorBody),
        (status = 503, description = "Trickplay not configured", body = ErrorBody),
    ),
    tag = "items"
)]
async fn get_trickplay_sprite(
    State(service): State<Option<TrickplayService>>,
    Path(item_id): Path<String>,
    auth: AuthUser,
) -> Result<Response, ApiError> {
    let service = service.ok_or_else(|| {
        ApiError::ServiceUnavailable(
            "trickplay thumbnail generation is not configured on this server".into(),
        )
    })?;
    let item_id = ItemId::parse_str(&item_id)?;

    // Library-grant gate first (H3/iDOR): an ungranted caller must not reach
    // the self-heal enqueue below (which would spawn whole-file ffmpeg work).
    mariner_core::services::access::assert_item_grant(
        service.pool(),
        item_id.clone(),
        auth.is_admin(),
        &auth.id(),
    )
    .await?;

    // Enforce content restrictions.
    let restriction = ContentRestriction::for_session(
        auth.is_admin(),
        auth.profile.max_content_rating.as_deref(),
        auth.pin_override_active,
    );
    mariner_core::services::parental::assert_item_viewable(
        service.pool(),
        restriction.as_ref(),
        item_id.clone(),
    )
    .await?;

    let path = match service.get_sprite_path(item_id.clone()).await {
        Ok(p) => p,
        Err(e) => {
            // Self-heal on both no-row (not generated) and file-missing
            // (row present but the sprite was deleted/corrupted) — the
            // on-demand pre-check treats a row without its file as absent.
            if matches!(
                e,
                TrickplayServiceError::TrickplayNotFound(_) | TrickplayServiceError::FileMissing(_)
            ) {
                service.generate_on_demand(item_id).await;
            }
            return Err(e.into());
        }
    };

    let data = tokio::fs::read(&path)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to read trickplay sprite file: {e}")))?;

    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "image/jpeg")
        .header(header::CACHE_CONTROL, "public, max-age=86400")
        .body(axum::body::Body::from(data))
        .map_err(|e| ApiError::Internal(format!("failed to build trickplay sprite response: {e}")))
}

/// `GET /api/v1/libraries/{id}/trickplay-status`
///
/// Returns the current state of the trickplay background worker pool:
/// queue depth, total processed, generated, already-fresh, and failed counts
/// (the recent-failure ring carries per-item paths + errors). Admin-only —
/// the failure detail is diagnostic for the admin investigating it (H4,
/// mirror of the markers-status gate). The library id is resolved so an
/// unknown library is a 404.
#[utoipa::path(
    get,
    path = "/api/v1/libraries/{id}/trickplay-status",
    tag = "libraries",
    params(
        ("id" = String, Path, description = "Library ID"),
    ),
    responses(
        (status = 200, description = "Pool status snapshot", body = TrickplayStatusResponse),
        (status = 401, description = "Authentication required"),
        (status = 403, description = "Admin only"),
        (status = 404, description = "Library not found", body = ErrorBody),
        (status = 422, description = "Invalid id", body = ErrorBody),
        (status = 503, description = "Trickplay not configured", body = ErrorBody),
    )
)]
async fn get_trickplay_status(
    State(state): State<crate::AppState>,
    State(pool): State<Option<TrickplayWorkerPool>>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<Json<TrickplayStatusResponse>, ApiError> {
    require_admin(&auth)?;
    let library_id = mariner_core::LibraryId::parse_str(&id)?;
    state.library_service.find_by_id(library_id).await?;
    let pool = pool.ok_or_else(|| {
        ApiError::ServiceUnavailable(
            "trickplay thumbnail generation is not configured on this server".into(),
        )
    })?;
    Ok(Json(TrickplayStatusResponse::from_pool_status(
        &pool.status(),
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_helpers::authenticated_test_state;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use mariner_core::test_support::seed_library;
    use mariner_core::LibraryType;
    use tower::util::ServiceExt;

    const LIB_ID: &str = "11111111-1111-4111-8111-111111111111";

    #[tokio::test]
    async fn trickplay_status_requires_authentication() {
        let (state, _token, _db) = authenticated_test_state().await;
        let app = router().with_state(state);

        // No cookie — the AuthUser extractor rejects with 401, even though
        // the status itself is not admin-only.
        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/libraries/{LIB_ID}/trickplay-status"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn trickplay_status_resolves_library_before_reporting_unconfigured() {
        let (state, token, db) = authenticated_test_state().await;
        let lib = seed_library(&db.handle, "Movies", LibraryType::Movie, "/media/movies").await;
        let app = router().with_state(state);

        // Known library, no trickplay pool in this test state → 503.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/libraries/{}/trickplay-status", lib.id))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::SERVICE_UNAVAILABLE);

        // Unknown library id resolves to 404 before the pool check.
        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/libraries/{LIB_ID}/trickplay-status"))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn trickplay_status_invalid_id_returns_422() {
        let (state, token, _db) = authenticated_test_state().await;
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/libraries/not-a-uuid/trickplay-status")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    }
}
