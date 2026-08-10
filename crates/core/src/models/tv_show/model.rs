//! Data types for TV shows (ADR-023: this module holds types only; the
//! repository lives in the sibling [`repo`] module).

use crate::domain::{LibraryId, ShowId};

/// A logical TV show (series), distinct from any single episode file.
/// Scaffolded by the scanner from filenames; enriched later by the pipeline.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct TvShow {
    pub id: ShowId,
    pub library_id: LibraryId,
    pub title: String,
    pub provider_id: Option<String>,
    pub provider: Option<String>,
    pub poster_url: Option<String>,
    pub overview: Option<String>,
    pub year: Option<i64>,
    pub content_rating: Option<String>,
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

/// Parameters for updating a show's metadata fields.
pub struct ShowMetadataUpdate<'a> {
    pub provider_id: Option<&'a str>,
    pub provider: Option<&'a str>,
    pub poster_url: Option<&'a str>,
    pub overview: Option<&'a str>,
    pub year: Option<i64>,
    pub content_rating: Option<&'a str>,
}
