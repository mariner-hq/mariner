//! Raw OpenAPI spec endpoint — serves `/api/v1/openapi.json`.
//!
//! The spec is generated at compile time by utoipa's proc macros and
//! embedded via [`crate::ApiDoc`]. This endpoint exposes it as raw JSON
//! for programmatic consumption by API clients and code generators.

use axum::routing::get;
use axum::{Json, Router};
use serde_json::Value;
use utoipa::OpenApi;

use crate::error::ApiError;
use crate::ApiDoc;

/// Routes for the raw-spec resource.
pub fn router() -> Router<crate::AppState> {
    Router::new().route("/api/v1/openapi.json", get(serve_spec))
}

/// Returns the full OpenAPI 3.1.0 spec as a JSON document.
pub async fn serve_spec() -> Result<Json<Value>, ApiError> {
    // The spec is a compile-time constant, so serialization is infallible in
    // practice — mapped to a 500 rather than a panic (ADR-006).
    serde_json::to_value(ApiDoc::openapi())
        .map(Json)
        .map_err(|e| ApiError::Internal(format!("failed to serialize OpenAPI spec: {e}")))
}
