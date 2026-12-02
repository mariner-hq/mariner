//! Enrichment endpoints — trigger metadata enrichment for a single
//! item.
//!
//! The bulk library-wide variant is deferred: it is a long-running operation
//! with cancellation and progress events that needs an async job/progress
//! channel (see `docs/plans/api-endpoint-roadmap.md` §3).

use crate::error::ApiError;
use crate::middleware::AuthUser;
use axum::Router;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::post;
use mariner_core::ItemId;
use mariner_core::parental::ContentRestriction;
use mariner_core::services::{EnrichmentService, ServiceError};

// Used in #[utoipa::path] — not referenced in non-macro Rust code.
#[allow(unused_imports)]
use crate::error::ErrorBody;

/// Routes for the enrichment resource.
pub fn router() -> Router<crate::AppState> {
    Router::new().route("/api/v1/items/:id/enrich", post(enrich_item))
}

/// Run metadata enrichment for a single item, synchronously.
///
/// Re-enrichment is idempotent: genres/cast/crew are cleared before being
/// rewritten inside one transaction. Returns 503 when no metadata providers
/// are configured on this server.
#[utoipa::path(
    post,
    path = "/api/v1/items/{id}/enrich",
    params(("id" = String, Path, description = "Media item id")),
    responses(
        (status = 204, description = "Item enriched"),
        (status = 404, description = "Item not found", body = ErrorBody),
        (status = 422, description = "Filename cannot be parsed into a search query", body = ErrorBody),
        (status = 503, description = "No metadata providers configured", body = ErrorBody),
        (status = 502, description = "Upstream provider failure", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "enrichment"
)]
pub async fn enrich_item(
    State(service): State<Option<EnrichmentService>>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    let service = service.ok_or_else(|| {
        ApiError::ServiceUnavailable("no metadata providers configured on this server".to_owned())
    })?;
    let restriction = ContentRestriction::for_session(
        auth.is_admin(),
        auth.profile.max_content_rating.as_deref(),
        auth.pin_override_active,
    );
    let item_id = ItemId::parse_str(&id)?;
    // N3: enrichment is a content mutation; apply the library grant as well as
    // the parental ceiling (the service only checks the latter).
    mariner_core::services::access::assert_item_grant(
        service.pool(),
        item_id.clone(),
        auth.is_admin(),
        &auth.id(),
    )
    .await?;
    service
        .enrich_item(item_id, restriction.as_ref())
        .await
        .map_err(|e| ApiError::from(ServiceError::from(e)))?;
    Ok(StatusCode::NO_CONTENT)
}
