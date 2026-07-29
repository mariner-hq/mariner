//! Raw OpenAPI spec endpoint — serves `/api/v1/openapi.json`.
//!
//! The spec is generated at compile time by utoipa's proc macros and
//! embedded via [`crate::ApiDoc`]. This endpoint exposes it as raw JSON
//! for programmatic consumption by API clients and code generators.

use axum::Json;
use serde_json::Value;
use utoipa::OpenApi;

use crate::ApiDoc;

/// Returns the full OpenAPI 3.1.0 spec as a JSON document.
pub async fn serve_spec() -> Json<Value> {
    Json(
        serde_json::to_value(ApiDoc::openapi())
            .expect("OpenAPI spec must serialize to JSON — this is a compile-time invariant"),
    )
}
