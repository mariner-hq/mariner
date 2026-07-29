//! Route definitions for the Mariner API.
//!
//! All routes are mounted under `/api/v1` in the main router.

pub mod health;

use axum::{routing::get, Router};

/// Build the versioned API sub-router (`/api/v1/...`).
pub fn router() -> Router<crate::AppState> {
    Router::new().route("/health", get(health::health_check))
}
