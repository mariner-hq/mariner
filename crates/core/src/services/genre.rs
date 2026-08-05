//! Genre service — genre list/detail with tagged-item counts (ADR-022).

use crate::domain::GenreId;
use crate::models::genre;
use crate::models::Genre;
use crate::parental::ContentRestriction;
use crate::services::ServiceError;
use sqlx::SqlitePool;

/// A genre paired with the number of media items tagged with it.
#[derive(Debug, Clone)]
pub struct GenreWithCount {
    /// The genre row.
    pub genre: Genre,
    /// Number of media items tagged with the genre.
    pub item_count: i64,
}

/// Genre capability: list all genres and fetch a single genre, each with
/// its tagged-item count.
#[derive(Clone)]
pub struct GenreService {
    pool: SqlitePool,
}

impl GenreService {
    /// Create a genre service backed by the given pool.
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// Return all genres ordered by name, each with its item count.
    pub async fn list_all(&self) -> Result<Vec<GenreWithCount>, ServiceError> {
        let genres = genre::find_all(&self.pool).await?;
        let ids: Vec<GenreId> = genres.iter().map(|g| g.id.clone()).collect();
        let counts = genre::count_items_by_genres_batch(&self.pool, &ids).await?;

        Ok(genres
            .into_iter()
            .map(|genre| GenreWithCount {
                item_count: counts.get(&genre.id).copied().unwrap_or(0),
                genre,
            })
            .collect())
    }

    /// Fetch a single genre with its item count.
    pub async fn get_by_id(
        &self,
        id: GenreId,
        restriction: Option<&ContentRestriction>,
    ) -> Result<GenreWithCount, ServiceError> {
        let genre = genre::find_by_id(&self.pool, id.clone()).await?;
        let item_count = genre::count_items_by_genre(&self.pool, id, restriction).await?;
        Ok(GenreWithCount { genre, item_count })
    }
}
