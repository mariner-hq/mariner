//! Data types for albums (ADR-023: this module holds types only; the
//! repository lives in the sibling [`repo`] module).

use crate::domain::{AlbumId, ArtistId};

/// An album belonging to an artist.
/// Links to an artist via `artist_id`. Albums are populated by the enrichment
/// pipeline (MAR-024), not by the scanner.
///
/// **Known simplification:** No disc-number support in v1. Multi-disc albums
/// with colliding track numbers (e.g. two discs each with "track 1") are not
/// handled — revisit if it matters in practice.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct Album {
    pub id: AlbumId,
    pub artist_id: ArtistId,
    pub title: String,
    pub year: Option<i64>,
    pub provider_id: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Fields needed to create a new album row.
#[derive(Debug, Clone)]
pub struct NewAlbum {
    pub artist_id: ArtistId,
    pub title: String,
    pub year: Option<i64>,
    pub provider_id: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}
