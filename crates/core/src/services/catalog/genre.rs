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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::UserId;
    use crate::test_support;

    /// Boot-synced catalog rows with no visible tags stay hidden from the list,
    /// and a tagged catalog genre appears with its canonical key.
    #[tokio::test]
    async fn list_all_hides_zero_count_catalog_rows_until_tagged() {
        let db = test_support::test_db().await;
        mariner_db::write_actor::sync_genre_catalog(&db.pool)
            .await
            .expect("sync catalog");
        let service = GenreService::new(db.pool.clone());
        let viewer = Viewer::admin(UserId::new());

        assert!(
            service
                .list_all(&viewer)
                .await
                .expect("empty list")
                .is_empty(),
            "zero-count catalog rows are not listed"
        );

        let lib = test_support::seed_library(
            &db.handle,
            "genre-list-test",
            crate::LibraryType::Movie,
            "",
        )
        .await;
        let item = test_support::seed_media_item(&db.handle, &lib.id, "/movies/listed.mkv").await;
        let action = mariner_db::models::genre::find_by_key(&db.pool, "action")
            .await
            .expect("find action")
            .expect("action synced");
        test_support::tag_genre(
            &db.handle,
            &mariner_db::models::genre::NewMediaItemGenre {
                media_item_id: item.id,
                genre_id: action.id,
                created_at: test_support::now_secs(),
            },
        )
        .await
        .expect("tag action");

        let list = service.list_all(&viewer).await.expect("list after tag");
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].genre.key, "action");
        assert_eq!(list[0].genre.name, "Action");
        assert_eq!(list[0].item_count, 1);
    }
}
