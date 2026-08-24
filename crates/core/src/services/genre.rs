//! Genre service — genre list/detail with tagged-item counts.

use crate::domain::GenreId;
use crate::models::{genre, media_item, Genre};
use crate::parental::ContentRestriction;
use crate::services::ServiceError;
use sqlx::SqlitePool;

/// A genre paired with the number of browse entries tagged with it (movies +
/// distinct TV shows — episodes never inflate the count).
#[derive(Debug, Clone)]
pub struct GenreWithCount {
    /// The genre row.
    pub genre: Genre,
    /// Number of browse entries (movie/music items + distinct TV shows).
    pub item_count: i64,
}

/// Genre capability: list all genres and fetch a single genre, each with
/// its browse-entry count.
#[derive(Clone)]
pub struct GenreService {
    pool: SqlitePool,
}

impl GenreService {
    /// Create a genre service backed by the given pool.
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// Return all genres ordered by name, each with its browse-entry count.
    pub async fn list_all(&self) -> Result<Vec<GenreWithCount>, ServiceError> {
        let genres = genre::find_all(&self.pool).await?;
        let ids: Vec<GenreId> = genres.iter().map(|g| g.id.clone()).collect();
        let counts = media_item::count_genre_browse_entries_batch(&self.pool, &ids).await?;

        Ok(genres
            .into_iter()
            .map(|genre| GenreWithCount {
                item_count: counts.get(&genre.id).copied().unwrap_or(0),
                genre,
            })
            .collect())
    }

    /// Fetch a single genre with its browse-entry count.
    pub async fn get_by_id(
        &self,
        id: GenreId,
        restriction: Option<&ContentRestriction>,
    ) -> Result<GenreWithCount, ServiceError> {
        let genre = genre::find_by_id(&self.pool, id.clone()).await?;
        // A genre's count is its browse entries: non-episode items + distinct
        // shows (episodes never inflate it), matching the genre list card.
        // `restriction` filters those entries on their rating, so the detail
        // count matches the restricted genre-items list it heads.
        let item_count =
            media_item::count_genre_browse_entries(&self.pool, id, restriction).await?;
        Ok(GenreWithCount { genre, item_count })
    }
}
