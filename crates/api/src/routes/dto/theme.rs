//! Theme catalog responses.

use mariner_core::services::{ThemeSource, ThemeSummary};
use serde::Serialize;
use utoipa::ToSchema;

/// One built-in (or uploaded) theme package in the catalog.
#[derive(Debug, Serialize, ToSchema)]
pub struct ThemeSummaryResponse {
    /// Stable theme id (e.g. `mariner-dark`).
    pub id: String,
    /// Human-readable name.
    pub name: String,
    /// Optional one-line description.
    pub description: Option<String>,
    /// `builtin` or `upload`.
    pub source: String,
    /// True for the server-wide active package.
    pub active: bool,
}

impl From<ThemeSummary> for ThemeSummaryResponse {
    fn from(summary: ThemeSummary) -> Self {
        Self {
            id: summary.id,
            name: summary.name,
            description: summary.description,
            source: match summary.source {
                ThemeSource::Builtin => "builtin".to_owned(),
                ThemeSource::Upload => "upload".to_owned(),
            },
            active: summary.active,
        }
    }
}
