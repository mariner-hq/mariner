//! Data types for TV seasons.

use crate::{SeasonId, ShowId};

/// A season belonging to a TV show. Season numbers are unique within a show.
///
/// The provider is inherited from the parent `TvShow`; this row stores only the
/// provider-specific season identifier.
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
    pub year: Option<i64>,
    /// Season premiere date (unix seconds).
    pub air_date: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone)]
pub struct NewTvSeason {
    pub show_id: ShowId,
    pub season_number: i64,
    pub provider_id: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}
