//! Genre service — genre list/detail with tagged-item counts.

use crate::GenreId;
use crate::services::ServiceError;
use crate::services::viewer::Viewer;
use mariner_db::models::error::ModelError;
use mariner_db::models::{Genre, GenreArtwork, genre, media_item};
use sqlx::SqlitePool;

/// A genre paired with its browse-entry count (movies + distinct TV shows,
/// never episodes) and the entry a card borrows artwork from.
#[derive(Debug, Clone)]
pub struct GenreWithCount {
    pub genre: Genre,
    pub item_count: i64,
    /// Representative poster source; `None` when no visible entry has artwork.
    pub artwork: Option<GenreArtwork>,
}

#[derive(Clone)]
pub struct GenreService {
    pool: SqlitePool,
}

impl GenreService {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// Every genre the viewer can see, ordered by name, with its browse-entry
    /// count; a genre with no visible entry is omitted, not shown as zero.
    pub async fn list_all(&self, viewer: &Viewer) -> Result<Vec<GenreWithCount>, ServiceError> {
        let genres = genre::find_all(&self.pool).await?;
        let ids: Vec<GenreId> = genres.iter().map(|g| g.id.clone()).collect();
        let (counts, artwork) = tokio::try_join!(
            media_item::count_genre_browse_entries_batch(
                &self.pool,
                &ids,
                viewer.restriction(),
                viewer.allowed_libraries(),
            ),
            genre::representative_artwork(
                &self.pool,
                &ids,
                viewer.restriction(),
                viewer.allowed_libraries(),
            ),
        )?;

        Ok(genres
            .into_iter()
            .filter_map(|genre| {
                let item_count = counts.get(&genre.id).copied().unwrap_or(0);
                (item_count > 0).then(|| GenreWithCount {
                    artwork: artwork.get(&genre.id).cloned(),
                    genre,
                    item_count,
                })
            })
            .collect())
    }

    /// Fetch one genre with its count, scoped to the viewer; no visible entry
    /// is reported as not found so existence does not leak.
    pub async fn get_by_id(
        &self,
        id: GenreId,
        viewer: &Viewer,
    ) -> Result<GenreWithCount, ServiceError> {
        let genre = genre::find_by_id(&self.pool, id.clone()).await?;
        // Count browse entries (non-episode items + distinct shows), matching
        // the genre list card.
        let (item_count, artwork) = tokio::try_join!(
            media_item::count_genre_browse_entries(
                &self.pool,
                id.clone(),
                viewer.restriction(),
                viewer.allowed_libraries(),
            ),
            genre::representative_artwork(
                &self.pool,
                std::slice::from_ref(&id),
                viewer.restriction(),
                viewer.allowed_libraries(),
            ),
        )?;
        if item_count == 0 {
            return Err(ModelError::GenreNotFound(id.to_string()).into());
        }
        Ok(GenreWithCount {
            genre,
            item_count,
            artwork: artwork.get(&id).cloned(),
        })
    }
}
