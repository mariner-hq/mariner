//! Enrichment endpoints — enqueue metadata enrichment for a single item.
//!
//! Enrichment is asynchronous: the route returns `202` with a job id and the
//! durable queue does the provider work. The bulk/async contract lives in
//! [`super::bulk`].

use crate::error::ApiError;
use crate::middleware::{AuthUser, require_admin};
use crate::routes::dto::EnrichmentAcceptedResponse;
use axum::Json;
use axum::Router;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::post;
use mariner_core::ItemId;
use mariner_core::services::{EnrichmentService, ServiceError};

// Used in #[utoipa::path] — not referenced in non-macro Rust code.
#[allow(unused_imports)]
use crate::error::ErrorBody;

/// Routes for the enrichment resource.
pub fn router() -> Router<crate::AppState> {
    Router::new().route("/api/v1/items/:id/enrich", post(enrich_item))
}

/// Enqueue metadata enrichment for a single item.
///
/// Re-enrichment is idempotent: genres/cast/crew are cleared before being
/// rewritten inside one transaction. Returns `202` with the job id; progress,
/// cancellation and retry are visible on the admin queue. Admin only.
#[utoipa::path(
    post,
    path = "/api/v1/items/{id}/enrich",
    params(("id" = String, Path, description = "Media item id")),
    responses(
        (status = 202, description = "Enrichment job accepted", body = EnrichmentAcceptedResponse),
        (status = 401, description = "Authentication required"),
        (status = 403, description = "Admin only"),
        (status = 404, description = "Item not found", body = ErrorBody),
        (status = 503, description = "No metadata providers configured", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "enrichment"
)]
pub async fn enrich_item(
    State(service): State<Option<EnrichmentService>>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<(StatusCode, Json<EnrichmentAcceptedResponse>), ApiError> {
    require_admin(&auth)?;
    let service = service.ok_or_else(|| {
        ApiError::ServiceUnavailable("no metadata providers configured on this server".to_owned())
    })?;
    let item_id = ItemId::parse_str(&id)?;
    let job_id = service
        .enqueue_item_job(item_id, Some(auth.id()))
        .await
        .map_err(|e| ApiError::from(ServiceError::from(e)))?;
    Ok((
        StatusCode::ACCEPTED,
        Json(EnrichmentAcceptedResponse {
            job_id: job_id.to_string(),
        }),
    ))
}
