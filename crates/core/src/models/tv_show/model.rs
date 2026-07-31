//! Data types for TV shows (ADR-023: this module holds types only; the
//! repository lives in the sibling [`repo`] module).

use crate::domain::{LibraryId, ShowId};

/// A logical TV show (series), distinct from any single episode file.
/// Populated by the enrichment pipeline (MAR-024), not by the scanner.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct TvShow {
    pub id: ShowId,
    pub library_id: LibraryId,
    pub title: String,
    pub provider_id: Option<String>,
    pub provider: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Fields needed to create a new TV show row.
#[derive(Debug, Clone)]
pub struct NewTvShow {
    pub library_id: LibraryId,
    pub title: String,
    pub provider_id: Option<String>,
    pub provider: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}
