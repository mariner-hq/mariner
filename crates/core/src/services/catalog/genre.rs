//! Genre service — genre list/detail with tagged-item counts.

use crate::GenreId;
use crate::services::ServiceError;
use crate::services::viewer::Viewer;
use mariner_db::models::error::ModelError;
use mariner_db::models::{Genre, GenreArtwork, genre, media_item};
use sqlx::SqlitePool;

/// A genre paired with the number of browse entries tagged with it (movies +
/// distinct TV shows — episodes never inflate the count) and the entry a card
/// borrows its artwork from.
#[derive(Debug, Clone)]
pub struct GenreWithCount {
    /// The genre row.
    pub genre: Genre,
    /// Number of browse entries (movie/music items + distinct TV shows).
    pub item_count: i64,
    /// The representative entry's poster source; `None` when no visible entry
    /// carries artwork.
    pub artwork: Option<GenreArtwork>,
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

    /// Return every genre the viewer can see, ordered by name, each with its
    /// browse-entry count and representative artwork.
    ///
    /// A genre is visible only when it has at least one entry inside the
    /// viewer's granted libraries and within their content ceiling; a genre
    /// whose only entries are hidden is omitted entirely rather than shown as
    /// a zero count.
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

    /// Fetch a single genre with its browse-entry count, scoped to the viewer.
    ///
    /// A genre with no entry the viewer may see is reported as not found — the
    /// same no-existence-leak rule the library and item detail paths use.
    pub async fn get_by_id(
        &self,
        id: GenreId,
        viewer: &Viewer,
    ) -> Result<GenreWithCount, ServiceError> {
        let genre = genre::find_by_id(&self.pool, id.clone()).await?;
        // A genre's count is its browse entries: non-episode items + distinct
        // shows (episodes never inflate it), matching the genre list card.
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
