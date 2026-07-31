//! Genre taxonomy and media-item-to-genre join operations (MAR-019).
//!
//! Genres attach at the `media_item_id` level uniformly for both movies and
//! TV — see MAR-019 design decision for the rejected alternative (show-level
//! genres for TV). This means a TV show's genre is duplicated across every
//! one of its episode rows, in exchange for a single uniform join path.

use crate::domain::{GenreId, ItemId};
use crate::models::error::ModelError;
use sqlx::SqlitePool;

/// A single genre in the flat taxonomy.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct Genre {
    pub id: GenreId,
    pub name: String,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Fields needed to create a new genre row.
#[derive(Debug, Clone)]
pub struct NewGenre {
    pub name: String,
    pub created_at: i64,
    pub updated_at: i64,
}

/// A join-row linking a media item to a genre.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct MediaItemGenre {
    pub id: i64,
    pub media_item_id: ItemId,
    pub genre_id: GenreId,
    pub created_at: i64,
}

/// Fields needed to tag a media item with a genre.
#[derive(Debug, Clone)]
pub struct NewMediaItemGenre {
    pub media_item_id: ItemId,
    pub genre_id: GenreId,
    pub created_at: i64,
}

// ---------------------------------------------------------------------------
// Genre repository functions
// ---------------------------------------------------------------------------

/// Insert a new genre and return the full row with its generated id.
///
/// # Errors
///
/// Returns `DatabaseError` if a genre with the same `name` already exists
/// (violates the `UNIQUE(name)` constraint).
pub async fn insert(pool: &SqlitePool, new: &NewGenre) -> Result<Genre, ModelError> {
    sqlx::query_as::<_, Genre>(
        "INSERT INTO genres (name, created_at, updated_at) \
         VALUES (?1, ?2, ?3) \
         RETURNING id, name, created_at, updated_at",
    )
    .bind(&new.name)
    .bind(new.created_at)
    .bind(new.updated_at)
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find a genre by its id.
pub async fn find_by_id(pool: &SqlitePool, id: GenreId) -> Result<Genre, ModelError> {
    sqlx::query_as::<_, Genre>(
        "SELECT id, name, created_at, updated_at \
         FROM genres WHERE id = ?1",
    )
    .bind(id)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?
    .ok_or_else(|| ModelError::GenreNotFound(id.to_string()))
}

/// List all genres ordered by name.
pub async fn find_all(pool: &SqlitePool) -> Result<Vec<Genre>, ModelError> {
    sqlx::query_as::<_, Genre>("SELECT id, name, created_at, updated_at FROM genres ORDER BY name")
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find a genre by name (case-sensitive exact match).
pub async fn find_by_name(pool: &SqlitePool, name: &str) -> Result<Option<Genre>, ModelError> {
    sqlx::query_as::<_, Genre>(
        "SELECT id, name, created_at, updated_at \
         FROM genres WHERE name = ?1",
    )
    .bind(name)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Delete a genre by its id.
///
/// Genre tags in `media_item_genres` are cascade-deleted automatically
/// (ON DELETE CASCADE on the FK). The `genres` row itself is removed.
/// This is idempotent — deleting a nonexistent genre returns `Ok(())`.
pub async fn delete(pool: &SqlitePool, id: GenreId) -> Result<(), ModelError> {
    sqlx::query("DELETE FROM genres WHERE id = ?1")
        .bind(id)
        .execute(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(())
}

// ---------------------------------------------------------------------------
// Join operations (media_item_genres)
// ---------------------------------------------------------------------------

/// Tag a media item with a genre. Inserts a row into `media_item_genres`.
///
/// # Errors
///
/// Returns `DatabaseError` if the same `(media_item_id, genre_id)` pair
/// already exists (violates the `UNIQUE(media_item_id, genre_id)` constraint).
pub async fn tag_item(
    pool: &SqlitePool,
    new: &NewMediaItemGenre,
) -> Result<MediaItemGenre, ModelError> {
    sqlx::query_as::<_, MediaItemGenre>(
        "INSERT INTO media_item_genres (media_item_id, genre_id, created_at) \
         VALUES (?1, ?2, ?3) \
         RETURNING id, media_item_id, genre_id, created_at",
    )
    .bind(new.media_item_id)
    .bind(new.genre_id)
    .bind(new.created_at)
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Remove a genre tag from a media item.
///
/// Returns `Ok(true)` if a row was actually deleted, `Ok(false)` if no
/// matching tag existed (idempotent).
pub async fn untag_item(
    pool: &SqlitePool,
    media_item_id: ItemId,
    genre_id: GenreId,
) -> Result<bool, ModelError> {
    let result = sqlx::query(
        "DELETE FROM media_item_genres \
         WHERE media_item_id = ?1 AND genre_id = ?2",
    )
    .bind(media_item_id)
    .bind(genre_id)
    .execute(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(result.rows_affected() > 0)
}

/// Find all genres tagged to a given media item.
pub async fn find_genres_for_item(
    pool: &SqlitePool,
    media_item_id: ItemId,
) -> Result<Vec<Genre>, ModelError> {
    sqlx::query_as::<_, Genre>(
        "SELECT g.id, g.name, g.created_at, g.updated_at \
         FROM genres g \
         JOIN media_item_genres mig ON mig.genre_id = g.id \
         WHERE mig.media_item_id = ?1 \
         ORDER BY g.name",
    )
    .bind(media_item_id)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Batch-fetch genres for multiple media items in a single JOIN query.
///
/// Returns a map from `media_item_id` → `Vec<Genre>` (ordered by name).
/// Items with no genres are omitted from the map — callers should treat a
/// missing key as an empty genre list.
pub async fn find_genres_for_items_batch(
    pool: &SqlitePool,
    media_item_ids: &[ItemId],
) -> Result<std::collections::HashMap<ItemId, Vec<Genre>>, ModelError> {
    if media_item_ids.is_empty() {
        return Ok(std::collections::HashMap::new());
    }

    use sqlx::QueryBuilder;

    let mut builder = QueryBuilder::<sqlx::Sqlite>::new(
        "SELECT mig.media_item_id, g.id, g.name, g.created_at, g.updated_at \
         FROM genres g \
         JOIN media_item_genres mig ON mig.genre_id = g.id \
         WHERE mig.media_item_id IN (",
    );
    let mut separated = builder.separated(",");
    for id in media_item_ids {
        separated.push_bind(id);
    }
    separated.push_unseparated(") ORDER BY g.name");

    #[derive(Debug, sqlx::FromRow)]
    struct GenreJoin {
        media_item_id: ItemId,
        id: GenreId,
        name: String,
        created_at: i64,
        updated_at: i64,
    }

    let rows = builder
        .build_query_as::<GenreJoin>()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    let mut map: std::collections::HashMap<ItemId, Vec<Genre>> = std::collections::HashMap::new();
    for row in rows {
        map.entry(row.media_item_id).or_default().push(Genre {
            id: row.id,
            name: row.name,
            created_at: row.created_at,
            updated_at: row.updated_at,
        });
    }

    Ok(map)
}

/// Parameters for a paginated reverse genre→item lookup.
#[derive(Debug, Clone)]
pub struct FindItemsByGenreParams {
    pub genre_id: GenreId,
    pub offset: i64,
    pub limit: i64,
}

/// Find media item ids tagged with a given genre, with pagination.
///
/// Returns the list of `media_item_id` values ordered by id. This is a
/// reverse-lookup: "which items have this genre?".
///
/// Returns an empty `Vec` if the genre exists but has no tagged items, or
/// if the genre id does not exist (callers should validate the genre id
/// separately if needed, and use [`count_items_by_genre`] to determine
/// the total for pagination metadata).
pub async fn find_item_ids_by_genre(
    pool: &SqlitePool,
    params: &FindItemsByGenreParams,
) -> Result<Vec<ItemId>, ModelError> {
    let rows: Vec<(ItemId,)> = sqlx::query_as(
        "SELECT media_item_id FROM media_item_genres \
         WHERE genre_id = ?1 ORDER BY media_item_id \
         LIMIT ?2 OFFSET ?3",
    )
    .bind(params.genre_id)
    .bind(params.limit)
    .bind(params.offset)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(rows.into_iter().map(|r| r.0).collect())
}

/// Return the count of media items tagged with a given genre.
pub async fn count_items_by_genre(pool: &SqlitePool, genre_id: GenreId) -> Result<i64, ModelError> {
    let row: (i64,) =
        sqlx::query_as("SELECT COUNT(*) as \"count!\" FROM media_item_genres WHERE genre_id = ?1")
            .bind(genre_id)
            .fetch_one(pool)
            .await
            .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(row.0)
}

/// Batch-count tagged items for multiple genres in a single GROUP BY query.
///
/// Returns a map from `genre_id` → count. Genres with zero tagged items are
/// omitted from the map — callers should treat a missing key as count 0.
pub async fn count_items_by_genres_batch(
    pool: &SqlitePool,
    genre_ids: &[GenreId],
) -> Result<std::collections::HashMap<GenreId, i64>, ModelError> {
    if genre_ids.is_empty() {
        return Ok(std::collections::HashMap::new());
    }

    use sqlx::QueryBuilder;

    let mut builder = QueryBuilder::<sqlx::Sqlite>::new(
        "SELECT genre_id, COUNT(*) as \"count\" FROM media_item_genres WHERE genre_id IN (",
    );
    let mut separated = builder.separated(",");
    for id in genre_ids {
        separated.push_bind(id);
    }
    separated.push_unseparated(") GROUP BY genre_id");

    #[derive(Debug, sqlx::FromRow)]
    struct GenreCount {
        genre_id: GenreId,
        count: i64,
    }

    let rows: Vec<GenreCount> = builder
        .build_query_as()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    let mut map = std::collections::HashMap::new();
    for row in rows {
        map.insert(row.genre_id, row.count);
    }

    Ok(map)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{GenreId, ItemId};
    use crate::models::media_item::{self, NewMediaItem};
    use crate::models::NewLibrary;
    use crate::models::{library, LibraryType};
    use crate::test_support;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn now() -> i64 {
        test_support::now_secs()
    }

    static NEXT_ITEM_ID: AtomicU64 = AtomicU64::new(0);

    /// Helper: insert a media item in a temporary library and return its id.
    async fn insert_test_media_item(pool: &sqlx::SqlitePool, t: i64) -> ItemId {
        let lib = library::insert(
            pool,
            &NewLibrary {
                name: format!(
                    "test_lib_genre_{}_{}",
                    t,
                    NEXT_ITEM_ID.fetch_add(1, Ordering::SeqCst)
                ),
                r#type: LibraryType::Movie,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert test library");

        let item = media_item::insert(
            pool,
            &NewMediaItem {
                library_id: lib.id,
                path: "/tmp/test.mkv".to_owned(),
                size: 1024,
                mtime: t,
                season_id: None,
                episode_number: None,
                album_id: None,
                track_number: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert test media item");

        item.id
    }

    // -----------------------------------------------------------------------
    // Genre CRUD
    // -----------------------------------------------------------------------

    #[tokio::test]
    async fn insert_and_find_genre() {
        let pool = test_support::test_pool().await;
        let t = now();

        let genre = insert(
            &pool,
            &NewGenre {
                name: "Action".to_owned(),
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert genre");

        assert_eq!(genre.name, "Action");
        assert!(genre.id > GenreId(0));

        let found = find_by_id(&pool, genre.id).await.expect("find_by_id");
        assert_eq!(found.id, genre.id);
        assert_eq!(found.name, "Action");
    }

    #[tokio::test]
    async fn find_by_id_returns_not_found_for_nonexistent_id() {
        let pool = test_support::test_pool().await;

        let err = find_by_id(&pool, GenreId(9999))
            .await
            .expect_err("should fail");
        assert!(
            matches!(&err, ModelError::GenreNotFound(id) if id == "9999"),
            "expected GenreNotFound(\"9999\"), got: {err}"
        );
    }

    #[tokio::test]
    async fn find_by_name_returns_genre_when_found() {
        let pool = test_support::test_pool().await;
        let t = now();

        insert(
            &pool,
            &NewGenre {
                name: "Comedy".to_owned(),
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert genre");

        let found = find_by_name(&pool, "Comedy").await.expect("find_by_name");
        assert!(found.is_some());
        assert_eq!(found.unwrap().name, "Comedy");
    }

    #[tokio::test]
    async fn find_by_name_returns_none_when_not_found() {
        let pool = test_support::test_pool().await;

        let found = find_by_name(&pool, "NonexistentGenre")
            .await
            .expect("find_by_name");
        assert!(found.is_none());
    }

    #[tokio::test]
    async fn insert_duplicate_genre_name_rejected() {
        let pool = test_support::test_pool().await;
        let t = now();

        insert(
            &pool,
            &NewGenre {
                name: "Drama".to_owned(),
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("first insert");

        let err = insert(
            &pool,
            &NewGenre {
                name: "Drama".to_owned(),
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect_err("duplicate should fail");

        let msg = err.to_string().to_lowercase();
        assert!(
            msg.contains("unique") || msg.contains("constraint"),
            "expected unique constraint error, got: {err}"
        );
    }

    #[tokio::test]
    async fn delete_genre_succeeds() {
        let pool = test_support::test_pool().await;
        let t = now();

        let genre = insert(
            &pool,
            &NewGenre {
                name: "Horror".to_owned(),
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert genre");

        delete(&pool, genre.id)
            .await
            .expect("delete should succeed");

        let err = find_by_id(&pool, genre.id)
            .await
            .expect_err("should be gone");
        assert!(matches!(&err, ModelError::GenreNotFound(_)));
    }

    #[tokio::test]
    async fn delete_nonexistent_genre_is_noop() {
        let pool = test_support::test_pool().await;
        delete(&pool, GenreId(9999))
            .await
            .expect("delete of missing id should be Ok");
    }

    // -----------------------------------------------------------------------
    // Tagging operations
    // -----------------------------------------------------------------------

    #[tokio::test]
    async fn tag_item_with_genre() {
        let pool = test_support::test_pool().await;
        let t = now();

        let item_id = insert_test_media_item(&pool, t).await;
        let genre = insert(
            &pool,
            &NewGenre {
                name: "Sci-Fi".to_owned(),
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert genre");

        let tag = tag_item(
            &pool,
            &NewMediaItemGenre {
                media_item_id: item_id,
                genre_id: genre.id,
                created_at: t,
            },
        )
        .await
        .expect("tag item");

        assert_eq!(tag.media_item_id, item_id);
        assert_eq!(tag.genre_id, genre.id);

        let genres = find_genres_for_item(&pool, item_id)
            .await
            .expect("find genres");
        assert_eq!(genres.len(), 1);
        assert_eq!(genres[0].name, "Sci-Fi");
    }

    #[tokio::test]
    async fn tag_item_with_multiple_genres() {
        let pool = test_support::test_pool().await;
        let t = now();

        let item_id = insert_test_media_item(&pool, t).await;

        let action = insert(
            &pool,
            &NewGenre {
                name: "Action".to_owned(),
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert Action");

        let comedy = insert(
            &pool,
            &NewGenre {
                name: "Comedy".to_owned(),
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert Comedy");

        let _ = tag_item(
            &pool,
            &NewMediaItemGenre {
                media_item_id: item_id,
                genre_id: action.id,
                created_at: t,
            },
        )
        .await
        .expect("tag Action");
        let _ = tag_item(
            &pool,
            &NewMediaItemGenre {
                media_item_id: item_id,
                genre_id: comedy.id,
                created_at: t,
            },
        )
        .await
        .expect("tag Comedy");

        let genres = find_genres_for_item(&pool, item_id)
            .await
            .expect("find genres");
        assert_eq!(genres.len(), 2);

        let names: Vec<&str> = genres.iter().map(|g| g.name.as_str()).collect();
        assert!(names.contains(&"Action"));
        assert!(names.contains(&"Comedy"));
    }

    #[tokio::test]
    async fn duplicate_tag_rejected() {
        let pool = test_support::test_pool().await;
        let t = now();

        let item_id = insert_test_media_item(&pool, t).await;
        let genre = insert(
            &pool,
            &NewGenre {
                name: "Thriller".to_owned(),
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert genre");

        tag_item(
            &pool,
            &NewMediaItemGenre {
                media_item_id: item_id,
                genre_id: genre.id,
                created_at: t,
            },
        )
        .await
        .expect("first tag");

        let err = tag_item(
            &pool,
            &NewMediaItemGenre {
                media_item_id: item_id,
                genre_id: genre.id,
                created_at: t,
            },
        )
        .await
        .expect_err("duplicate should fail");

        let msg = err.to_string().to_lowercase();
        assert!(
            msg.contains("unique") || msg.contains("constraint"),
            "expected unique constraint error, got: {err}"
        );
    }

    #[tokio::test]
    async fn untag_item_removes_tag() {
        let pool = test_support::test_pool().await;
        let t = now();

        let item_id = insert_test_media_item(&pool, t).await;
        let genre = insert(
            &pool,
            &NewGenre {
                name: "Adventure".to_owned(),
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert genre");

        tag_item(
            &pool,
            &NewMediaItemGenre {
                media_item_id: item_id,
                genre_id: genre.id,
                created_at: t,
            },
        )
        .await
        .expect("tag item");

        let removed = untag_item(&pool, item_id, genre.id)
            .await
            .expect("untag item");
        assert!(removed, "expected a row to be deleted");

        let genres = find_genres_for_item(&pool, item_id)
            .await
            .expect("find genres");
        assert!(genres.is_empty(), "expected no genres after untag");
    }

    #[tokio::test]
    async fn untag_nonexistent_tag_is_idempotent() {
        let pool = test_support::test_pool().await;
        let t = now();

        let item_id = insert_test_media_item(&pool, t).await;
        let genre = insert(
            &pool,
            &NewGenre {
                name: "Animation".to_owned(),
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert genre");

        // Untag without ever tagging.
        let removed = untag_item(&pool, item_id, genre.id)
            .await
            .expect("untag item");
        assert!(!removed, "expected no row to be deleted");
    }

    // -----------------------------------------------------------------------
    // Reverse lookup: find items by genre
    // -----------------------------------------------------------------------

    #[tokio::test]
    async fn find_items_by_genre_returns_tagged_items() {
        let pool = test_support::test_pool().await;
        let t = now();

        let item_a = insert_test_media_item(&pool, t).await;
        let item_b = insert_test_media_item(&pool, t).await;

        let genre = insert(
            &pool,
            &NewGenre {
                name: "Musical".to_owned(),
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert genre");

        tag_item(
            &pool,
            &NewMediaItemGenre {
                media_item_id: item_a,
                genre_id: genre.id,
                created_at: t,
            },
        )
        .await
        .expect("tag A");
        tag_item(
            &pool,
            &NewMediaItemGenre {
                media_item_id: item_b,
                genre_id: genre.id,
                created_at: t,
            },
        )
        .await
        .expect("tag B");

        let item_ids = find_item_ids_by_genre(
            &pool,
            &FindItemsByGenreParams {
                genre_id: genre.id,
                offset: 0,
                limit: 100,
            },
        )
        .await
        .expect("find items by genre");
        assert_eq!(item_ids.len(), 2);
        assert!(item_ids.contains(&item_a));
        assert!(item_ids.contains(&item_b));
    }

    #[tokio::test]
    async fn find_items_by_genre_returns_empty_when_no_tags() {
        let pool = test_support::test_pool().await;
        let t = now();

        let genre = insert(
            &pool,
            &NewGenre {
                name: "Documentary".to_owned(),
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert genre");

        let item_ids = find_item_ids_by_genre(
            &pool,
            &FindItemsByGenreParams {
                genre_id: genre.id,
                offset: 0,
                limit: 100,
            },
        )
        .await
        .expect("find items by genre");
        assert!(item_ids.is_empty());
    }

    #[tokio::test]
    async fn count_items_by_genre_works() {
        let pool = test_support::test_pool().await;
        let t = now();

        let item = insert_test_media_item(&pool, t).await;
        let genre = insert(
            &pool,
            &NewGenre {
                name: "Western".to_owned(),
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert genre");

        assert_eq!(
            count_items_by_genre(&pool, genre.id).await.expect("count"),
            0,
            "no items yet"
        );

        tag_item(
            &pool,
            &NewMediaItemGenre {
                media_item_id: item,
                genre_id: genre.id,
                created_at: t,
            },
        )
        .await
        .expect("tag");

        assert_eq!(
            count_items_by_genre(&pool, genre.id).await.expect("count"),
            1,
            "one item tagged"
        );
    }

    #[tokio::test]
    async fn find_items_by_genre_paginates_correctly() {
        let pool = test_support::test_pool().await;
        let t = now();

        let genre = insert(
            &pool,
            &NewGenre {
                name: "Paginated".to_owned(),
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert genre");

        // Tag 5 items with the genre.
        let mut item_ids = Vec::with_capacity(5);
        for _ in 0..5 {
            let item_id = insert_test_media_item(&pool, t).await;
            tag_item(
                &pool,
                &NewMediaItemGenre {
                    media_item_id: item_id,
                    genre_id: genre.id,
                    created_at: t,
                },
            )
            .await
            .expect("tag item");
            item_ids.push(item_id);
        }

        // Total count should be 5.
        assert_eq!(
            count_items_by_genre(&pool, genre.id).await.expect("count"),
            5
        );

        // Page 1: offset 0, limit 2.
        let page1 = find_item_ids_by_genre(
            &pool,
            &FindItemsByGenreParams {
                genre_id: genre.id,
                offset: 0,
                limit: 2,
            },
        )
        .await
        .expect("page 1");
        assert_eq!(page1.len(), 2);
        assert_eq!(page1, &item_ids[0..2]);

        // Page 2: offset 2, limit 2.
        let page2 = find_item_ids_by_genre(
            &pool,
            &FindItemsByGenreParams {
                genre_id: genre.id,
                offset: 2,
                limit: 2,
            },
        )
        .await
        .expect("page 2");
        assert_eq!(page2.len(), 2);
        assert_eq!(page2, &item_ids[2..4]);

        // Page 3 (partial): offset 4, limit 2.
        let page3 = find_item_ids_by_genre(
            &pool,
            &FindItemsByGenreParams {
                genre_id: genre.id,
                offset: 4,
                limit: 2,
            },
        )
        .await
        .expect("page 3");
        assert_eq!(page3.len(), 1);
        assert_eq!(page3, &item_ids[4..5]);

        // Page 4 (empty): offset 6, limit 2.
        let page4 = find_item_ids_by_genre(
            &pool,
            &FindItemsByGenreParams {
                genre_id: genre.id,
                offset: 6,
                limit: 2,
            },
        )
        .await
        .expect("page 4");
        assert!(page4.is_empty());
    }

    // -----------------------------------------------------------------------
    // Cascade behaviour
    // -----------------------------------------------------------------------

    #[tokio::test]
    async fn deleting_media_item_removes_genre_tags_but_not_genre() {
        let pool = test_support::test_pool().await;
        let t = now();

        let item_id = insert_test_media_item(&pool, t).await;
        let genre = insert(
            &pool,
            &NewGenre {
                name: "Crime".to_owned(),
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert genre");

        tag_item(
            &pool,
            &NewMediaItemGenre {
                media_item_id: item_id,
                genre_id: genre.id,
                created_at: t,
            },
        )
        .await
        .expect("tag item");

        // Delete the media item.
        media_item::delete(&pool, item_id)
            .await
            .expect("delete media item");

        // The genre row should still exist.
        let found = find_by_id(&pool, genre.id)
            .await
            .expect("genre still exists");
        assert_eq!(found.name, "Crime", "genre row must survive item deletion");

        // The tag should be gone.
        let item_ids = find_item_ids_by_genre(
            &pool,
            &FindItemsByGenreParams {
                genre_id: genre.id,
                offset: 0,
                limit: 100,
            },
        )
        .await
        .expect("find items by genre");
        assert!(
            item_ids.is_empty(),
            "genre tags should cascade-delete with the item"
        );
    }

    #[tokio::test]
    async fn deleting_genre_cascades_its_tags() {
        let pool = test_support::test_pool().await;
        let t = now();

        let item_id = insert_test_media_item(&pool, t).await;
        let genre = insert(
            &pool,
            &NewGenre {
                name: "Fantasy".to_owned(),
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert genre");

        tag_item(
            &pool,
            &NewMediaItemGenre {
                media_item_id: item_id,
                genre_id: genre.id,
                created_at: t,
            },
        )
        .await
        .expect("tag item");

        // Delete the genre.
        delete(&pool, genre.id).await.expect("delete genre");

        // The genre row should be gone.
        let err = find_by_id(&pool, genre.id)
            .await
            .expect_err("genre deleted");
        assert!(matches!(&err, ModelError::GenreNotFound(_)));

        // The item should still exist (media_item not cascade-deleted).
        let item = media_item::find_by_id(&pool, item_id)
            .await
            .expect("media item still exists");
        assert_eq!(item.id, item_id, "deleting a genre must not delete items");
    }
}
