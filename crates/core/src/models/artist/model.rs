//! Data types for artists (ADR-023: this module holds types only; the
//! repository lives in the sibling [`repo`] module).

use crate::domain::ArtistId;

/// A music artist. Artists are global entities (no library_id) — they can
/// appear in multiple libraries. Populated by the enrichment pipeline (MAR-024),
/// not by the scanner.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct Artist {
    pub id: ArtistId,
    pub name: String,
    pub provider_id: Option<String>,
    pub provider: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Fields needed to create a new artist row.
#[derive(Debug, Clone)]
pub struct NewArtist {
    pub name: String,
    pub provider_id: Option<String>,
    pub provider: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}
