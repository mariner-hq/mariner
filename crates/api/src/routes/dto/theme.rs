//! Theme catalog responses (ADR-089).

use mariner_core::services::ThemeSummary;
use serde::Serialize;
use utoipa::ToSchema;

/// One built-in (or, later, custom) theme package in the catalog.
#[derive(Debug, Serialize, ToSchema)]
pub struct ThemeSummaryResponse {
    /// Stable theme id (e.g. `mariner-dark`).
    pub id: String,
    /// Human-readable name.
    pub name: String,
    /// Optional one-line description.
    pub description: Option<String>,
}

impl From<ThemeSummary> for ThemeSummaryResponse {
    fn from(summary: ThemeSummary) -> Self {
        Self {
            id: summary.id,
            name: summary.name,
            description: summary.description,
        }
    }
}
