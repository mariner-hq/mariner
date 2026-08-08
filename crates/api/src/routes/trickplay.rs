//! Trickplay scrubbing thumbnails endpoints (MAR-044).
//!
//! Serves the per-frame manifest and sprite sheet JPEG for seek-bar
//! thumbnail previews. Trickplay data is generated during enrichment;
//! items without generated data return 404.

use crate::error::ApiError;
use crate::middleware::AuthUser;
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

// ---------------------------------------------------------------------------
// Router
// ---------------------------------------------------------------------------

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

// ---------------------------------------------------------------------------
// Handlers
// ---------------------------------------------------------------------------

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

    // Enforce content restrictions (MAR-034).
    let restriction = ContentRestriction::for_session(
        auth.is_admin(),
        auth.user.max_content_rating.as_deref(),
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

    // Enforce content restrictions (MAR-034).
    let restriction = ContentRestriction::for_session(
        auth.is_admin(),
        auth.user.max_content_rating.as_deref(),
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
            if matches!(e, TrickplayServiceError::TrickplayNotFound(_)) {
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
/// queue depth, total processed, generated, already-fresh, and failed counts.
/// Returns 503 if trickplay is not configured.
#[utoipa::path(
    get,
    path = "/api/v1/libraries/{id}/trickplay-status",
    tag = "libraries",
    params(
        ("id" = String, Path, description = "Library ID"),
    ),
    responses(
        (status = 200, description = "Pool status snapshot", body = TrickplayStatusResponse),
        (status = 404, description = "Library not found or trickplay disabled"),
        (status = 503, description = "Trickplay not configured", body = ErrorBody),
    )
)]
async fn get_trickplay_status(
    State(pool): State<Option<TrickplayWorkerPool>>,
) -> Result<Json<TrickplayStatusResponse>, ApiError> {
    let pool = pool.ok_or_else(|| {
        ApiError::ServiceUnavailable(
            "trickplay thumbnail generation is not configured on this server".into(),
        )
    })?;
    Ok(Json(TrickplayStatusResponse::from_pool_status(
        &pool.status(),
    )))
}
