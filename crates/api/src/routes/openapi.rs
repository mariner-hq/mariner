//! Raw OpenAPI spec endpoint — serves the compile-time-generated spec at
//! `/api/v1/openapi.json` for API clients and code generators.

use axum::routing::get;
use axum::{Json, Router};
use serde_json::Value;
use utoipa::OpenApi;

use crate::ApiDoc;
use crate::error::ApiError;

/// Routes for the raw-spec resource.
pub fn router() -> Router<crate::AppState> {
    Router::new().route("/api/v1/openapi.json", get(serve_spec))
}

/// Returns the full OpenAPI 3.1.0 spec as a JSON document.
pub async fn serve_spec() -> Result<Json<Value>, ApiError> {
    // Compile-time constant: a serialization failure becomes a 500, not a panic.
    serde_json::to_value(ApiDoc::openapi())
        .map(Json)
        .map_err(|e| ApiError::Internal(format!("failed to serialize OpenAPI spec: {e}")))
}
