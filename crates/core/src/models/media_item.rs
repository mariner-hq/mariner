use crate::models::error::ModelError;
use sqlx::QueryBuilder;
use sqlx::SqlitePool;

/// An individual media file discovered during a scan.
/// Links to a library via `library_id`.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct MediaItem {
    pub id: i64,
    pub library_id: i64,
    pub path: String,
    pub size: i64,
    pub mtime: i64,
    /// `NULL` if the file is present on disk; a Unix timestamp if the file
    /// was found missing during a scan. Set by the scanner (MAR-005); never
    /// hard-deleted per ADR-011.
    pub missing_since: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Fields needed to create a new media item row.
#[derive(Debug, Clone)]
pub struct NewMediaItem {
    pub library_id: i64,
    pub path: String,
    pub size: i64,
    pub mtime: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

/// A media item joined with its library data.
/// Flat struct for `sqlx::FromRow` compatibility with a JOIN query.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct MediaItemWithLibrary {
    pub id: i64,
    pub library_id: i64,
    pub path: String,
    pub size: i64,
    pub mtime: i64,
    pub created_at: i64,
    pub updated_at: i64,
    pub library_name: String,
    pub library_type: String,
}

/// Insert a new media item and return the full row with its generated id.
pub async fn insert(pool: &SqlitePool, new: &NewMediaItem) -> Result<MediaItem, ModelError> {
    sqlx::query_as::<_, MediaItem>(
        "INSERT INTO media_items (library_id, path, size, mtime, created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6) \
         RETURNING id, library_id, path, size, mtime, missing_since, created_at, updated_at",
    )
    .bind(new.library_id)
    .bind(&new.path)
    .bind(new.size)
    .bind(new.mtime)
    .bind(new.created_at)
    .bind(new.updated_at)
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find a media item by its id.
pub async fn find_by_id(pool: &SqlitePool, id: i64) -> Result<MediaItem, ModelError> {
    sqlx::query_as::<_, MediaItem>(
        "SELECT id, library_id, path, size, mtime, missing_since, created_at, updated_at \
         FROM media_items WHERE id = ?1",
    )
    .bind(id)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?
    .ok_or_else(|| ModelError::MediaItemNotFound(id.to_string()))
}

/// Find a media item by its path and library id (used after insert to retrieve the row).
pub async fn find_by_path_and_library(
    pool: &SqlitePool,
    path: &str,
    library_id: i64,
) -> Result<MediaItem, ModelError> {
    sqlx::query_as::<_, MediaItem>(
        "SELECT id, library_id, path, size, mtime, missing_since, created_at, updated_at \
         FROM media_items WHERE path = ?1 AND library_id = ?2",
    )
    .bind(path)
    .bind(library_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?
    .ok_or_else(|| ModelError::MediaItemNotFound(format!("{path} in library {library_id}")))
}

/// Thin struct for the scanner's preload step — carries the fields needed
/// to detect changes without fetching the full row.
#[derive(Debug, Clone)]
pub struct ScanPreload {
    pub id: i64,
    pub path: String,
    pub size: i64,
    pub mtime: i64,
    pub missing_since: Option<i64>,
}

/// Preload scan-relevant data (id, size, mtime, missing_since) for every
/// media item in a library, keyed by path. Used by the scanner to avoid
/// per-file DB lookups.
pub async fn find_scan_preload_by_library_id(
    pool: &SqlitePool,
    library_id: i64,
) -> Result<Vec<ScanPreload>, ModelError> {
    sqlx::query_as::<_, (i64, String, i64, i64, Option<i64>)>(
        "SELECT id, path, size, mtime, missing_since FROM media_items WHERE library_id = ?1",
    )
    .bind(library_id)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
    .map(|rows| {
        rows.into_iter()
            .map(|(id, path, size, mtime, missing_since)| ScanPreload {
                id,
                path,
                size,
                mtime,
                missing_since,
            })
            .collect()
    })
}

/// Find all media items belonging to a library, ordered by path.
///
/// **Warning:** Loads every row without limit — prefer
/// [`find_by_library_id_paginated`] for production callers.
pub async fn find_by_library_id(
    pool: &SqlitePool,
    library_id: i64,
) -> Result<Vec<MediaItem>, ModelError> {
    sqlx::query_as::<_, MediaItem>(
        "SELECT id, library_id, path, size, mtime, missing_since, created_at, updated_at \
         FROM media_items WHERE library_id = ?1 ORDER BY path",
    )
    .bind(library_id)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find media items in a library with offset/limit pagination, ordered by path.
pub async fn find_by_library_id_paginated(
    pool: &SqlitePool,
    library_id: i64,
    offset: i64,
    limit: i64,
) -> Result<Vec<MediaItem>, ModelError> {
    sqlx::query_as::<_, MediaItem>(
        "SELECT id, library_id, path, size, mtime, missing_since, created_at, updated_at \
         FROM media_items WHERE library_id = ?1 ORDER BY path LIMIT ?2 OFFSET ?3",
    )
    .bind(library_id)
    .bind(limit)
    .bind(offset)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Count media items in a library.
pub async fn count_by_library_id(pool: &SqlitePool, library_id: i64) -> Result<i64, ModelError> {
    let row: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM media_items WHERE library_id = ?1")
        .bind(library_id)
        .fetch_one(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.0)
}

/// Batch-count media items per library — one query instead of N.
///
/// Returns a map from library_id → count. Libraries with zero items are
/// omitted from the result.
pub async fn counts_by_library_ids(
    pool: &SqlitePool,
    library_ids: &[i64],
) -> Result<std::collections::HashMap<i64, i64>, ModelError> {
    if library_ids.is_empty() {
        return Ok(std::collections::HashMap::new());
    }

    let mut builder = sqlx::QueryBuilder::new(
        "SELECT library_id, COUNT(*) FROM media_items WHERE library_id IN (",
    );
    let mut separated = builder.separated(", ");
    for id in library_ids {
        separated.push_bind(*id);
    }
    separated.push_unseparated(") GROUP BY library_id");

    let rows: Vec<(i64, i64)> = builder
        .build_query_as()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(rows.into_iter().collect())
}

/// Search media items by title substring, optionally filtered by library type.
///
/// Joins through `media_metadata` and `libraries` to match against the
/// effective metadata title (not the raw filename). Uses simple
/// `LIKE '%query%'` matching — not FTS5 (deferred to a future task).
pub async fn search_by_title(
    pool: &SqlitePool,
    query: &str,
    media_type: Option<&str>,
    offset: i64,
    limit: i64,
) -> Result<Vec<MediaItem>, ModelError> {
    sqlx::query_as::<_, MediaItem>(
        "SELECT mi.id, mi.library_id, mi.path, mi.size, mi.mtime, \
                mi.missing_since, mi.created_at, mi.updated_at \
         FROM media_items mi \
         JOIN media_metadata mm ON mm.media_item_id = mi.id \
         JOIN libraries l ON l.id = mi.library_id \
         WHERE mm.title LIKE '%' || ?1 || '%' \
           AND (?2 IS NULL OR l.type = ?2) \
         ORDER BY mm.title \
         LIMIT ?3 OFFSET ?4",
    )
    .bind(query)
    .bind(media_type)
    .bind(limit)
    .bind(offset)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Count media items matching a title search, optionally filtered by library type.
pub async fn count_search_by_title(
    pool: &SqlitePool,
    query: &str,
    media_type: Option<&str>,
) -> Result<i64, ModelError> {
    let row: (i64,) = sqlx::query_as(
        "SELECT COUNT(*) \
         FROM media_items mi \
         JOIN media_metadata mm ON mm.media_item_id = mi.id \
         JOIN libraries l ON l.id = mi.library_id \
         WHERE mm.title LIKE '%' || ?1 || '%' \
           AND (?2 IS NULL OR l.type = ?2)",
    )
    .bind(query)
    .bind(media_type)
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.0)
}

/// Preload all paths for a library into a collection.
///
/// Used by the scanner to avoid per-file DB lookups during a scan
/// (one bulk SELECT instead of N individual checks).
pub async fn find_paths_by_library_id(
    pool: &SqlitePool,
    library_id: i64,
) -> Result<Vec<String>, ModelError> {
    let rows: Vec<(String,)> = sqlx::query_as("SELECT path FROM media_items WHERE library_id = ?1")
        .bind(library_id)
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(rows.into_iter().map(|r| r.0).collect())
}

/// Find a media item with its library name and type via JOIN.
pub async fn find_with_library_by_id(
    pool: &SqlitePool,
    id: i64,
) -> Result<MediaItemWithLibrary, ModelError> {
    sqlx::query_as::<_, MediaItemWithLibrary>(
        "SELECT mi.id, mi.library_id, mi.path, mi.size, mi.mtime, \
                mi.created_at, mi.updated_at, \
                l.name AS library_name, l.type AS library_type \
         FROM media_items mi \
         JOIN libraries l ON l.id = mi.library_id \
         WHERE mi.id = ?1",
    )
    .bind(id)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?
    .ok_or_else(|| ModelError::MediaItemNotFound(id.to_string()))
}

/// Update only the size, mtime, and updated_at of a media item.
///
/// Used by the scanner when a file's size or mtime has changed (MAR-005).
/// Does **not** touch any other columns — in particular, it does not modify
/// `missing_since` or any metadata-related data, so a re-encoded file's
/// TMDb match and manual overrides survive a routine mtime change.
pub async fn update_size_mtime(
    pool: &SqlitePool,
    id: i64,
    size: i64,
    mtime: i64,
) -> Result<MediaItem, ModelError> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| ModelError::DatabaseError(format!("system clock error: {e}")))?
        .as_secs() as i64;

    let result =
        sqlx::query("UPDATE media_items SET size = ?1, mtime = ?2, updated_at = ?3 WHERE id = ?4")
            .bind(size)
            .bind(mtime)
            .bind(now)
            .bind(id)
            .execute(pool)
            .await
            .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    if result.rows_affected() == 0 {
        return Err(ModelError::MediaItemNotFound(id.to_string()));
    }

    find_by_id(pool, id).await
}

/// Set `missing_since` on a media item. Called by the scanner when a
/// previously-known file is no longer found on disk.
pub async fn mark_missing(
    pool: &SqlitePool,
    id: i64,
    missing_since: i64,
) -> Result<MediaItem, ModelError> {
    let result =
        sqlx::query("UPDATE media_items SET missing_since = ?1, updated_at = ?2 WHERE id = ?3")
            .bind(missing_since)
            .bind(missing_since)
            .bind(id)
            .execute(pool)
            .await
            .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    if result.rows_affected() == 0 {
        return Err(ModelError::MediaItemNotFound(id.to_string()));
    }

    find_by_id(pool, id).await
}

/// Clear `missing_since` back to `NULL` (file has reappeared on disk).
/// Returns the updated row on success, or `MediaItemNotFound` if no row
/// matches.
pub async fn clear_missing(pool: &SqlitePool, id: i64) -> Result<MediaItem, ModelError> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| ModelError::DatabaseError(format!("system clock error: {e}")))?
        .as_secs() as i64;

    let result =
        sqlx::query("UPDATE media_items SET missing_since = NULL, updated_at = ?1 WHERE id = ?2")
            .bind(now)
            .bind(id)
            .execute(pool)
            .await
            .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    if result.rows_affected() == 0 {
        return Err(ModelError::MediaItemNotFound(id.to_string()));
    }

    find_by_id(pool, id).await
}

/// Update the size and mtime of a media item.
/// Returns the updated row on success, or `MediaItemNotFound` if no row matches.
pub async fn update(
    pool: &SqlitePool,
    id: i64,
    size: i64,
    mtime: i64,
) -> Result<MediaItem, ModelError> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| ModelError::DatabaseError(format!("system clock error: {e}")))?
        .as_secs() as i64;

    let result =
        sqlx::query("UPDATE media_items SET size = ?1, mtime = ?2, updated_at = ?3 WHERE id = ?4")
            .bind(size)
            .bind(mtime)
            .bind(now)
            .bind(id)
            .execute(pool)
            .await
            .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    if result.rows_affected() == 0 {
        return Err(ModelError::MediaItemNotFound(id.to_string()));
    }

    find_by_id(pool, id).await
}

/// Delete a media item by its id.
/// Returns `Ok(())` whether or not a matching row existed.
pub async fn delete(pool: &SqlitePool, id: i64) -> Result<(), ModelError> {
    sqlx::query("DELETE FROM media_items WHERE id = ?1")
        .bind(id)
        .execute(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(())
}

// ---------------------------------------------------------------------------
// Batch operations — used by the scanner for bulk inserts/updates. Each
// function manages its own transaction so callers don't need to pass one.
//
// Wrapping thousands of individual INSERTs in a single transaction avoids
// per-row fsync overhead (the dominant cold-start bottleneck).
// ---------------------------------------------------------------------------

/// Maximum rows per batch INSERT statement.
///
/// Derived from SQLite's `SQLITE_MAX_VARIABLE_NUMBER` (32,766 since v3.32.0),
/// divided by 6 bind-parameters per row, with comfortable headroom.
/// Verified against the bundled SQLite 3.51.3 shipped by `libsqlite3-sys` 0.37.
const BATCH_CHUNK_SIZE: usize = 2_000;

/// Bulk-insert many media items in a single transaction.
///
/// Uses `INSERT OR IGNORE` so that a unique-constraint violation on one row
/// silently skips that row rather than aborting the entire batch. Returns the
/// number of rows actually inserted.
pub async fn insert_batch(pool: &SqlitePool, items: &[NewMediaItem]) -> Result<u64, ModelError> {
    if items.is_empty() {
        return Ok(0);
    }

    let mut total_inserted: u64 = 0;

    let mut tx = pool
        .begin()
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    // Process in chunks to stay within SQLite's bind-parameter limit.
    // All chunks share one transaction — a single fsync at commit time.
    for chunk in items.chunks(BATCH_CHUNK_SIZE) {
        let mut qb: QueryBuilder<sqlx::Sqlite> = QueryBuilder::new(
            "INSERT OR IGNORE INTO media_items (library_id, path, size, mtime, created_at, updated_at) ",
        );

        qb.push_values(chunk, |mut b, item| {
            b.push_bind(item.library_id)
                .push_bind(&item.path)
                .push_bind(item.size)
                .push_bind(item.mtime)
                .push_bind(item.created_at)
                .push_bind(item.updated_at);
        });

        let query = qb.build();
        let result = query
            .execute(&mut *tx)
            .await
            .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

        total_inserted += result.rows_affected();
    }

    tx.commit()
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(total_inserted)
}

/// Bulk-update size and mtime for many media items.
///
/// Each update is an individual statement; all are wrapped in a single
/// transaction so the fsync is amortised across every row.
pub async fn update_size_mtime_batch(
    pool: &SqlitePool,
    updates: &[(i64, i64, i64)], // (id, size, mtime)
) -> Result<(), ModelError> {
    if updates.is_empty() {
        return Ok(());
    }

    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| ModelError::DatabaseError(format!("system clock error: {e}")))?
        .as_secs() as i64;

    let mut tx = pool
        .begin()
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    for (id, size, mtime) in updates {
        sqlx::query("UPDATE media_items SET size = ?1, mtime = ?2, updated_at = ?3 WHERE id = ?4")
            .bind(size)
            .bind(mtime)
            .bind(now)
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    }

    tx.commit()
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(())
}

/// Bulk-clear `missing_since` for many media items (files reappeared).
pub async fn clear_missing_batch(pool: &SqlitePool, ids: &[i64]) -> Result<(), ModelError> {
    if ids.is_empty() {
        return Ok(());
    }

    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| ModelError::DatabaseError(format!("system clock error: {e}")))?
        .as_secs() as i64;

    let mut tx = pool
        .begin()
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    for id in ids {
        sqlx::query("UPDATE media_items SET missing_since = NULL, updated_at = ?1 WHERE id = ?2")
            .bind(now)
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    }

    tx.commit()
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(())
}

/// Bulk-set `missing_since` for many media items (files gone missing).
pub async fn mark_missing_batch(
    pool: &SqlitePool,
    ids: &[i64],
    missing_since: i64,
) -> Result<(), ModelError> {
    if ids.is_empty() {
        return Ok(());
    }

    let mut tx = pool
        .begin()
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    for id in ids {
        sqlx::query("UPDATE media_items SET missing_since = ?1, updated_at = ?2 WHERE id = ?3")
            .bind(missing_since)
            .bind(missing_since)
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    }

    tx.commit()
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{library, LibraryType, NewLibrary, NewMediaItem};
    use crate::test_support;

    // ------------------------------------------------------------------
    // insert
    // ------------------------------------------------------------------

    #[tokio::test]
    async fn insert_media_item_linked_to_library() {
        let pool = test_support::test_pool().await;
        let t = test_support::now_secs();

        let lib = library::insert(
            &pool,
            &NewLibrary {
                name: "TV Shows".to_owned(),
                r#type: LibraryType::Tv,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert library");

        let item = insert(
            &pool,
            &NewMediaItem {
                library_id: lib.id,
                path: "/tv/s01e01.mkv".to_owned(),
                size: 1_500_000_000,
                mtime: t,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert media item");

        let joined = find_with_library_by_id(&pool, item.id)
            .await
            .expect("find media item with library");

        assert_eq!(joined.path, "/tv/s01e01.mkv");
        assert_eq!(joined.library_name, "TV Shows");
        assert_eq!(joined.library_type, "tv");
    }

    #[tokio::test]
    async fn duplicate_library_id_path_is_rejected() {
        let pool = test_support::test_pool().await;
        let t = test_support::now_secs();

        let lib = library::insert(
            &pool,
            &NewLibrary {
                name: "Music".to_owned(),
                r#type: LibraryType::Music,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert library");

        let new_item = NewMediaItem {
            library_id: lib.id,
            path: "/music/track.flac".to_owned(),
            size: 50_000_000,
            mtime: t,
            created_at: t,
            updated_at: t,
        };

        insert(&pool, &new_item).await.expect("first insert");

        let err = insert(&pool, &new_item)
            .await
            .expect_err("duplicate should be rejected");

        let msg = err.to_string().to_lowercase();
        assert!(
            msg.contains("unique") || msg.contains("constraint"),
            "expected unique/constraint error, got: {err}"
        );
    }

    #[tokio::test]
    async fn nonexistent_library_id_is_rejected() {
        let pool = test_support::test_pool().await;
        let t = test_support::now_secs();

        let err = insert(
            &pool,
            &NewMediaItem {
                library_id: 999,
                path: "/some/path.mkv".to_owned(),
                size: 100_000_000,
                mtime: t,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect_err("should fail FK constraint");

        let msg = err.to_string().to_lowercase();
        assert!(
            msg.contains("foreign") || msg.contains("constraint"),
            "expected foreign key constraint error, got: {err}"
        );
    }

    /// Two different libraries scanning the same path should each get their
    /// own independent `media_items` row (the UNIQUE constraint is on
    /// `(library_id, path)`, not `path` alone).
    #[tokio::test]
    async fn same_path_different_libraries_dont_conflict() {
        let pool = test_support::test_pool().await;
        let t = test_support::now_secs();

        let lib_a = library::insert(
            &pool,
            &NewLibrary {
                name: "HD Movies".to_owned(),
                r#type: LibraryType::Movie,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert library A");

        let lib_b = library::insert(
            &pool,
            &NewLibrary {
                name: "4K Movies".to_owned(),
                r#type: LibraryType::Movie,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert library B");

        // Same file path in both libraries.
        let item_a = insert(
            &pool,
            &NewMediaItem {
                library_id: lib_a.id,
                path: "/movies/the_movie.mkv".to_owned(),
                size: 1_000_000_000,
                mtime: t,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert in library A");

        let item_b = insert(
            &pool,
            &NewMediaItem {
                library_id: lib_b.id,
                path: "/movies/the_movie.mkv".to_owned(),
                size: 1_000_000_000,
                mtime: t,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert in library B");

        // Each item has its own id.
        assert_ne!(
            item_a.id, item_b.id,
            "same path in different libraries should produce distinct rows"
        );

        // Each belongs to the correct library.
        assert_eq!(item_a.library_id, lib_a.id);
        assert_eq!(item_b.library_id, lib_b.id);

        // Each library's item list is independent.
        let items_a = find_by_library_id(&pool, lib_a.id)
            .await
            .expect("library A items");
        assert_eq!(items_a.len(), 1);
        assert_eq!(items_a[0].id, item_a.id);

        let items_b = find_by_library_id(&pool, lib_b.id)
            .await
            .expect("library B items");
        assert_eq!(items_b.len(), 1);
        assert_eq!(items_b[0].id, item_b.id);
    }

    // ------------------------------------------------------------------
    // find_by_id
    // ------------------------------------------------------------------

    #[tokio::test]
    async fn find_by_id_sad_not_found() {
        let pool = test_support::test_pool().await;

        let err = find_by_id(&pool, 99999)
            .await
            .expect_err("should return MediaItemNotFound");

        assert!(
            matches!(&err, ModelError::MediaItemNotFound(_)),
            "expected MediaItemNotFound, got: {err}"
        );
    }

    // ------------------------------------------------------------------
    // find_by_path_and_library
    // ------------------------------------------------------------------

    #[tokio::test]
    async fn find_by_path_and_library_happy() {
        let pool = test_support::test_pool().await;
        let t = test_support::now_secs();

        let lib = library::insert(
            &pool,
            &NewLibrary {
                name: "Movies".to_owned(),
                r#type: LibraryType::Movie,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert library");

        let item = insert(
            &pool,
            &NewMediaItem {
                library_id: lib.id,
                path: "/movies/test.mkv".to_owned(),
                size: 1_000_000_000,
                mtime: t,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert media item");

        let found = find_by_path_and_library(&pool, "/movies/test.mkv", lib.id)
            .await
            .expect("should find by path and library");

        assert_eq!(found.id, item.id);
        assert_eq!(found.path, "/movies/test.mkv");
        assert_eq!(found.library_id, lib.id);
    }

    #[tokio::test]
    async fn find_by_path_and_library_sad_not_found() {
        let pool = test_support::test_pool().await;

        let err = find_by_path_and_library(&pool, "/nonexistent/path.mkv", 999)
            .await
            .expect_err("should return MediaItemNotFound");

        assert!(
            matches!(&err, ModelError::MediaItemNotFound(_)),
            "expected MediaItemNotFound, got: {err}"
        );
    }

    // ------------------------------------------------------------------
    // find_by_library_id
    // ------------------------------------------------------------------

    #[tokio::test]
    async fn find_by_library_id_happy() {
        let pool = test_support::test_pool().await;
        let t = test_support::now_secs();

        let lib = library::insert(
            &pool,
            &NewLibrary {
                name: "Music".to_owned(),
                r#type: LibraryType::Music,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert library");

        // Insert two items.
        insert(
            &pool,
            &NewMediaItem {
                library_id: lib.id,
                path: "/music/a_track.flac".to_owned(),
                size: 10_000_000,
                mtime: t,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert first media item");

        insert(
            &pool,
            &NewMediaItem {
                library_id: lib.id,
                path: "/music/b_track.flac".to_owned(),
                size: 20_000_000,
                mtime: t,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert second media item");

        let items = find_by_library_id(&pool, lib.id)
            .await
            .expect("should find items");

        assert_eq!(items.len(), 2);
        // ORDER BY path — a_track before b_track.
        assert_eq!(items[0].path, "/music/a_track.flac");
        assert_eq!(items[1].path, "/music/b_track.flac");
    }

    #[tokio::test]
    async fn find_by_library_id_sad_empty() {
        let pool = test_support::test_pool().await;
        let t = test_support::now_secs();

        let lib = library::insert(
            &pool,
            &NewLibrary {
                name: "Empty".to_owned(),
                r#type: LibraryType::Movie,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert library");

        let items = find_by_library_id(&pool, lib.id)
            .await
            .expect("should return empty vec, not error");

        assert!(items.is_empty());
    }

    // ------------------------------------------------------------------
    // update
    // ------------------------------------------------------------------

    #[tokio::test]
    async fn update_happy() {
        let pool = test_support::test_pool().await;
        let t = test_support::now_secs();

        let lib = library::insert(
            &pool,
            &NewLibrary {
                name: "Movies".to_owned(),
                r#type: LibraryType::Movie,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert library");

        let item = insert(
            &pool,
            &NewMediaItem {
                library_id: lib.id,
                path: "/movies/update_test.mkv".to_owned(),
                size: 500_000_000,
                mtime: t,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert media item");

        let new_size = 600_000_000;
        let new_mtime = t + 3600;

        let updated = update(&pool, item.id, new_size, new_mtime)
            .await
            .expect("update should succeed");

        assert_eq!(updated.id, item.id);
        assert_eq!(updated.size, new_size);
        assert_eq!(updated.mtime, new_mtime);
        assert!(updated.updated_at >= t, "updated_at should be refreshed");
    }

    #[tokio::test]
    async fn update_sad_not_found() {
        let pool = test_support::test_pool().await;
        let t = test_support::now_secs();

        let err = update(&pool, 99999, 100, t)
            .await
            .expect_err("should return MediaItemNotFound");

        assert!(
            matches!(&err, ModelError::MediaItemNotFound(_)),
            "expected MediaItemNotFound, got: {err}"
        );
    }

    // ------------------------------------------------------------------
    // delete
    // ------------------------------------------------------------------

    #[tokio::test]
    async fn delete_happy() {
        let pool = test_support::test_pool().await;
        let t = test_support::now_secs();

        let lib = library::insert(
            &pool,
            &NewLibrary {
                name: "Movies".to_owned(),
                r#type: LibraryType::Movie,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert library");

        let item = insert(
            &pool,
            &NewMediaItem {
                library_id: lib.id,
                path: "/movies/delete_me.mkv".to_owned(),
                size: 300_000_000,
                mtime: t,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert media item");

        delete(&pool, item.id).await.expect("delete should succeed");

        // Verify it's gone.
        let err = find_by_id(&pool, item.id)
            .await
            .expect_err("item should be gone");

        assert!(
            matches!(&err, ModelError::MediaItemNotFound(_)),
            "expected MediaItemNotFound, got: {err}"
        );
    }

    #[tokio::test]
    async fn delete_sad_nonexistent() {
        let pool = test_support::test_pool().await;

        // Deleting an id that never existed should still return Ok(()).
        delete(&pool, 99999)
            .await
            .expect("delete of nonexistent id should return Ok");
    }

    // ------------------------------------------------------------------
    // search_by_title / count_search_by_title
    // ------------------------------------------------------------------

    #[tokio::test]
    async fn search_by_title_finds_substring_match() {
        let pool = test_support::test_pool().await;
        let t = test_support::now_secs();

        let lib = library::insert(
            &pool,
            &NewLibrary {
                name: "Search Movies".to_owned(),
                r#type: LibraryType::Movie,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert library");

        let item = insert(
            &pool,
            &NewMediaItem {
                library_id: lib.id,
                path: "/movies/found.mkv".to_owned(),
                size: 1_000_000_000,
                mtime: t,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert item");

        crate::models::media_metadata::insert(
            &pool,
            &crate::models::NewMediaMetadata {
                media_item_id: item.id,
                title: "Example Title".to_owned(),
                year: Some(2010),
                runtime: Some(148),
                overview: None,
                poster_url: None,
                provider_id: None,
                provider: None,
                release_date: None,
                vote_average: None,
                vote_count: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert metadata");

        // Substring match
        let results = search_by_title(&pool, "incept", None, 0, 20)
            .await
            .expect("search");
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].id, item.id);

        // No match
        let empty = search_by_title(&pool, "zzzznomatch", None, 0, 20)
            .await
            .expect("search");
        assert!(empty.is_empty());
    }

    #[tokio::test]
    async fn search_by_title_respects_type_filter() {
        let pool = test_support::test_pool().await;
        let t = test_support::now_secs();

        // Movie library
        let movie_lib = library::insert(
            &pool,
            &NewLibrary {
                name: "Filter Movies".to_owned(),
                r#type: LibraryType::Movie,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert movie lib");

        // TV library
        let tv_lib = library::insert(
            &pool,
            &NewLibrary {
                name: "Filter TV".to_owned(),
                r#type: LibraryType::Tv,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert tv lib");

        let movie_item = insert(
            &pool,
            &NewMediaItem {
                library_id: movie_lib.id,
                path: "/movies/shared_title.mkv".to_owned(),
                size: 1_000_000_000,
                mtime: t,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert movie item");

        let tv_item = insert(
            &pool,
            &NewMediaItem {
                library_id: tv_lib.id,
                path: "/tv/shared_title.mkv".to_owned(),
                size: 500_000_000,
                mtime: t,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert tv item");

        crate::models::media_metadata::insert(
            &pool,
            &crate::models::NewMediaMetadata {
                media_item_id: movie_item.id,
                title: "Shared Title".to_owned(),
                year: Some(2020),
                runtime: Some(120),
                overview: None,
                poster_url: None,
                provider_id: None,
                provider: None,
                release_date: None,
                vote_average: None,
                vote_count: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert movie metadata");

        crate::models::media_metadata::insert(
            &pool,
            &crate::models::NewMediaMetadata {
                media_item_id: tv_item.id,
                title: "Shared Title".to_owned(),
                year: Some(2021),
                runtime: Some(45),
                overview: None,
                poster_url: None,
                provider_id: None,
                provider: None,
                release_date: None,
                vote_average: None,
                vote_count: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert tv metadata");

        // Without filter: both
        let all = search_by_title(&pool, "Shared", None, 0, 20)
            .await
            .expect("search all");
        assert_eq!(all.len(), 2);

        // With movie filter
        let movies = search_by_title(&pool, "Shared", Some("movie"), 0, 20)
            .await
            .expect("search movies");
        assert_eq!(movies.len(), 1);
        assert_eq!(movies[0].id, movie_item.id);

        // With tv filter
        let tv = search_by_title(&pool, "Shared", Some("tv"), 0, 20)
            .await
            .expect("search tv");
        assert_eq!(tv.len(), 1);
        assert_eq!(tv[0].id, tv_item.id);
    }

    #[tokio::test]
    async fn search_by_title_respects_pagination() {
        let pool = test_support::test_pool().await;
        let t = test_support::now_secs();

        let lib = library::insert(
            &pool,
            &NewLibrary {
                name: "Paginate Movies".to_owned(),
                r#type: LibraryType::Movie,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert library");

        // Insert 3 items all with titles containing "Page"
        for (i, title) in ["Page One", "Page Two", "Page Three"].iter().enumerate() {
            let item = insert(
                &pool,
                &NewMediaItem {
                    library_id: lib.id,
                    path: format!("/movies/page_{i}.mkv"),
                    size: 1_000_000_000,
                    mtime: t,
                    created_at: t,
                    updated_at: t,
                },
            )
            .await
            .expect("insert item");

            crate::models::media_metadata::insert(
                &pool,
                &crate::models::NewMediaMetadata {
                    media_item_id: item.id,
                    title: title.to_string(),
                    year: Some(2020 + i as i64),
                    runtime: Some(120),
                    overview: None,
                    poster_url: None,
                    provider_id: None,
                    provider: None,
                    release_date: None,
                    vote_average: None,
                    vote_count: None,
                    created_at: t,
                    updated_at: t,
                },
            )
            .await
            .expect("insert metadata");
        }

        // First page: limit=2
        let page1 = search_by_title(&pool, "Page", None, 0, 2)
            .await
            .expect("search page1");
        assert_eq!(page1.len(), 2);

        // Second page: offset=2, limit=2
        let page2 = search_by_title(&pool, "Page", None, 2, 2)
            .await
            .expect("search page2");
        assert_eq!(page2.len(), 1);
    }

    #[tokio::test]
    async fn count_search_by_title_returns_correct_total() {
        let pool = test_support::test_pool().await;
        let t = test_support::now_secs();

        let lib = library::insert(
            &pool,
            &NewLibrary {
                name: "Count Movies".to_owned(),
                r#type: LibraryType::Movie,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert library");

        // Insert 2 items
        for (i, title) in ["Count One", "Count Two"].iter().enumerate() {
            let item = insert(
                &pool,
                &NewMediaItem {
                    library_id: lib.id,
                    path: format!("/movies/count_{i}.mkv"),
                    size: 1_000_000_000,
                    mtime: t,
                    created_at: t,
                    updated_at: t,
                },
            )
            .await
            .expect("insert item");

            crate::models::media_metadata::insert(
                &pool,
                &crate::models::NewMediaMetadata {
                    media_item_id: item.id,
                    title: title.to_string(),
                    year: Some(2020),
                    runtime: Some(120),
                    overview: None,
                    poster_url: None,
                    provider_id: None,
                    provider: None,
                    release_date: None,
                    vote_average: None,
                    vote_count: None,
                    created_at: t,
                    updated_at: t,
                },
            )
            .await
            .expect("insert metadata");
        }

        let count = count_search_by_title(&pool, "Count", None)
            .await
            .expect("count");
        assert_eq!(count, 2);

        let count_no_match = count_search_by_title(&pool, "Nonexistent", None)
            .await
            .expect("count no match");
        assert_eq!(count_no_match, 0);
    }
}
