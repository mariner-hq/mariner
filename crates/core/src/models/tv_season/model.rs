//! Data types for TV seasons; the repository lives in the sibling [`repo`]
//! module.

use crate::domain::{SeasonId, ShowId};

/// A season belonging to a TV show.
/// Links to a show via `show_id`. Season numbers are unique within a show.
///
/// The provider (TMDb, TVDb, etc.) is inherited from the parent `TvShow` —
/// this table stores only the provider-specific season identifier.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct TvSeason {
    pub id: SeasonId,
    pub show_id: ShowId,
    pub season_number: i64,
    pub provider_id: Option<String>,
    pub poster_url: Option<String>,
    /// Landscape artwork — usually inherits the show's backdrop in the UI.
    pub backdrop_url: Option<String>,
    pub overview: Option<String>,
    pub name: Option<String>,
    /// Release year of the season, when the provider returns one.
    pub year: Option<i64>,
    /// Season premiere date (unix seconds).
    pub air_date: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Fields needed to create a new TV season row.
#[derive(Debug, Clone)]
pub struct NewTvSeason {
    pub show_id: ShowId,
    pub season_number: i64,
    pub provider_id: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}
