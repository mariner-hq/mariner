//! Data types for TV shows; the repository lives in the sibling [`repo`] module.

use crate::{LibraryId, ShowId};

/// A logical TV show (series), distinct from any episode file. Scaffolded by the
/// scanner from filenames and enriched later.
#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
pub struct TvShow {
    pub id: ShowId,
    pub library_id: LibraryId,
    pub title: String,
    pub provider_id: Option<String>,
    pub provider: Option<String>,
    pub poster_url: Option<String>,
    /// Landscape artwork — the poster stays the universal fallback.
    pub backdrop_url: Option<String>,
    pub overview: Option<String>,
    pub year: Option<i64>,
    pub content_rating: Option<String>,
    /// Broadcast status ("Ended", "Returning Series", …).
    pub status: Option<String>,
    pub original_language: Option<String>,
    pub original_country: Option<String>,
    /// First broadcast network (providers return a list; the first name is stored).
    pub original_network: Option<String>,
    pub first_aired: Option<i64>,
    pub last_aired: Option<i64>,
    pub next_aired: Option<i64>,
    /// Average episode runtime in minutes.
    pub average_runtime: Option<i64>,
    /// Provider popularity/score signal.
    pub score: Option<f64>,
    pub mariner_score: Option<f64>,
    pub mariner_popularity: Option<f64>,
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

/// One matched show's episode-level health gaps.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct EpisodeGapShow {
    pub id: ShowId,
    pub title: String,
    /// Present local episodes (regular seasons) without real metadata.
    pub unmatched_local: i64,
    /// Provider episodes (regular seasons) with no present local file.
    pub provider_only: i64,
    /// Both sides' gaps in specials (season 0), kept out of the headline counts.
    pub special_gaps: i64,
}

/// Parameters for updating a show's metadata fields.
pub struct ShowMetadataUpdate<'a> {
    pub provider_id: Option<&'a str>,
    pub provider: Option<&'a str>,
    pub poster_url: Option<&'a str>,
    pub backdrop_url: Option<&'a str>,
    pub overview: Option<&'a str>,
    pub year: Option<i64>,
    pub content_rating: Option<&'a str>,
}
