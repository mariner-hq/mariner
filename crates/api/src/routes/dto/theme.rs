//! Theme catalog responses.

use mariner_core::services::{ThemeSource, ThemeSummary};
use serde::Serialize;
use utoipa::ToSchema;

/// Where a package came from.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ThemeSourceResponse {
    Builtin,
    Upload,
}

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
    pub source: ThemeSourceResponse,
    /// True for the server-wide active package.
    pub active: bool,
}

impl ThemeSummaryResponse {
    /// Build from a catalog summary.
    pub fn from_summary(summary: ThemeSummary) -> Self {
        Self {
            id: summary.id,
            name: summary.name,
            description: summary.description,
            source: match summary.source {
                ThemeSource::Builtin => ThemeSourceResponse::Builtin,
                ThemeSource::Upload => ThemeSourceResponse::Upload,
            },
            active: summary.active,
        }
    }
}

impl From<ThemeSummary> for ThemeSummaryResponse {
    fn from(summary: ThemeSummary) -> Self {
        Self::from_summary(summary)
    }
}
