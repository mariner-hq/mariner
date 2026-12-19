use super::*;

#[cfg_attr(not(feature = "test-utils"), allow(dead_code))]
/// Insert a new media item and return the full row with its generated id.
// Used by the api crate's tests via the test-utils feature.
pub async fn insert(
    write_actor: &WriteActorHandle,
    new: &NewMediaItem,
) -> Result<MediaItem, ModelError> {
    let id = ItemId::new();

    write_actor
        .insert(
            WritePriority::Low,
            TableName::MediaItems,
            vec![
                "id",
                "library_id",
                "path",
                "size",
                "mtime",
                "created_at",
                "updated_at",
                "season_id",
                "episode_number",
                "album_id",
                "track_number",
            ],
            vec![
                SqlValue::text(id.to_string()),
                SqlValue::text(new.library_id().to_string()),
                SqlValue::text(new.path()),
                SqlValue::integer(new.size()),
                SqlValue::integer(new.mtime()),
                SqlValue::integer(new.created_at()),
                SqlValue::integer(new.updated_at()),
                SqlValue::opt_text(new.season_id().map(|s| s.to_string())),
                SqlValue::opt_integer(new.episode_number()),
                SqlValue::opt_text(new.album_id().map(|s| s.to_string())),
                SqlValue::opt_integer(new.track_number()),
            ],
        )
        .await
        .map_err(ModelError::from)?;

    Ok(MediaItem {
        id,
        library_id: new.library_id(),
        path: new.path().to_owned(),
        size: new.size(),
        mtime: new.mtime(),
        missing_since: None,
        season_id: new.season_id(),
        episode_number: new.episode_number(),
        album_id: new.album_id(),
        track_number: new.track_number(),
        created_at: new.created_at(),
        updated_at: new.updated_at(),
    })
}

/// Find a media item by its id. Compile-time checked against the `.sqlx`
/// offline metadata, so a schema rename cannot silently reach runtime.
pub async fn find_by_id(pool: &SqlitePool, id: ItemId) -> Result<MediaItem, ModelError> {
    sqlx::query_as!(
        MediaItem,
        "SELECT id AS \"id!: ItemId\", \
                library_id AS \"library_id!: LibraryId\", \
                path AS \"path!: String\", \
                size AS \"size!: i64\", \
                mtime AS \"mtime!: i64\", \
                missing_since AS \"missing_since?: i64\", \
                season_id AS \"season_id?: SeasonId\", \
                episode_number AS \"episode_number?: i64\", \
                album_id AS \"album_id?: AlbumId\", \
                track_number AS \"track_number?: i64\", \
                created_at AS \"created_at!: i64\", \
                updated_at AS \"updated_at!: i64\" \
         FROM media_items WHERE id = ?1",
        id
    )
    .fetch_optional(pool)
    .await
    .map_err(ModelError::from)?
    .ok_or_else(|| ModelError::MediaItemNotFound(id.to_string()))
}

/// The rating pair for one item, or `None` when the item does not exist.
pub async fn find_restriction_ratings(
    pool: &SqlitePool,
    id: ItemId,
) -> Result<Option<RestrictionRatings>, ModelError> {
    sqlx::query_as!(
        RestrictionRatings,
        "SELECT mm.content_rating AS \"item_rating?: String\", \
                ts_show.content_rating AS \"show_rating?: String\" \
         FROM media_items mi \
         LEFT JOIN media_metadata mm ON mm.media_item_id = mi.id \
         LEFT JOIN tv_seasons ts ON ts.id = mi.season_id \
         LEFT JOIN tv_shows ts_show ON ts_show.id = ts.show_id \
         WHERE mi.id = ?1",
        id
    )
    .fetch_optional(pool)
    .await
    .map_err(ModelError::from)
}

/// Restriction ratings for many items in one query, so a downloads page does
/// not issue one query per row on every poll.
pub async fn find_restriction_ratings_bulk(
    pool: &SqlitePool,
    ids: &[ItemId],
) -> Result<std::collections::HashMap<ItemId, RestrictionRatings>, ModelError> {
    if ids.is_empty() {
        return Ok(std::collections::HashMap::new());
    }
    let mut query = QueryBuilder::<Sqlite>::new(
        "SELECT mi.id, mm.content_rating AS item_rating, \
                ts_show.content_rating AS show_rating \
         FROM media_items mi \
         LEFT JOIN media_metadata mm ON mm.media_item_id = mi.id \
         LEFT JOIN tv_seasons ts ON ts.id = mi.season_id \
         LEFT JOIN tv_shows ts_show ON ts_show.id = ts.show_id \
         WHERE mi.id IN (",
    );
    let mut separated = query.separated(", ");
    for id in ids {
        separated.push_bind(id.to_string());
    }
    separated.push_unseparated(")");

    let rows = query
        .build_query_as::<(ItemId, Option<String>, Option<String>)>()
        .fetch_all(pool)
        .await
        .map_err(ModelError::from)?;
    Ok(rows
        .into_iter()
        .map(|(id, item_rating, show_rating)| {
            (
                id,
                RestrictionRatings {
                    item_rating,
                    show_rating,
                },
            )
        })
        .collect())
}

/// The library a media item belongs to; `MediaItemNotFound` if it does not exist.
pub async fn find_library_id(pool: &SqlitePool, id: ItemId) -> Result<LibraryId, ModelError> {
    sqlx::query_scalar!(
        "SELECT library_id AS \"library_id!: LibraryId\" FROM media_items WHERE id = ?1",
        id.clone()
    )
    .fetch_optional(pool)
    .await
    .map_err(ModelError::from)?
    .ok_or_else(|| ModelError::MediaItemNotFound(id.to_string()))
}

/// The season a media item belongs to (`None` for movies/music).
pub async fn find_season_id(pool: &SqlitePool, id: ItemId) -> Result<Option<SeasonId>, ModelError> {
    sqlx::query_scalar!(
        "SELECT season_id AS \"season_id?: SeasonId\" FROM media_items WHERE id = ?1",
        id.clone()
    )
    .fetch_optional(pool)
    .await
    .map_err(ModelError::from)?
    .ok_or_else(|| ModelError::MediaItemNotFound(id.to_string()))
}

/// Find a media item by its path and library id (used after insert to retrieve the row).
// Used by this crate's tests only.
#[cfg_attr(not(test), allow(dead_code))]
pub async fn find_by_path_and_library(
    pool: &SqlitePool,
    path: &str,
    library_id: LibraryId,
) -> Result<MediaItem, ModelError> {
    sqlx::query_as!(
        MediaItem,
        "SELECT id AS \"id!: ItemId\", \
                library_id AS \"library_id!: LibraryId\", \
                path AS \"path!: String\", \
                size AS \"size!: i64\", \
                mtime AS \"mtime!: i64\", \
                missing_since AS \"missing_since?: i64\", \
                season_id AS \"season_id?: SeasonId\", \
                episode_number AS \"episode_number?: i64\", \
                album_id AS \"album_id?: AlbumId\", \
                track_number AS \"track_number?: i64\", \
                created_at AS \"created_at!: i64\", \
                updated_at AS \"updated_at!: i64\" \
         FROM media_items WHERE path = ?1 AND library_id = ?2",
        path,
        library_id.clone()
    )
    .fetch_optional(pool)
    .await
    .map_err(ModelError::from)?
    .ok_or_else(|| ModelError::MediaItemNotFound(format!("{path} in library {library_id}")))
}

/// Preload scan-relevant fields (id, size, mtime, missing_since) for every item
/// in a library, so the scanner avoids per-file DB lookups.
pub async fn find_scan_preload_by_library_id(
    pool: &SqlitePool,
    library_id: LibraryId,
) -> Result<Vec<ScanPreload>, ModelError> {
    sqlx::query_as!(
        ScanPreload,
        "SELECT id AS \"id!: ItemId\", \
                path AS \"path!: String\", \
                size AS \"size!: i64\", \
                mtime AS \"mtime!: i64\", \
                missing_since AS \"missing_since?: i64\", \
                season_id AS \"season_id?: SeasonId\", \
                episode_number AS \"episode_number?: i64\", \
                device_id AS \"device_id?: i64\", \
                inode AS \"inode?: i64\" \
         FROM media_items WHERE library_id = ?1",
        library_id
    )
    .fetch_all(pool)
    .await
    .map_err(ModelError::from)
}

/// Find all media items in a library, ordered by path.
///
/// **Warning:** loads every row without limit — listings go through the browse
/// engine; this exists for tests and diagnostics.
// Used by the api crate's tests via the test-utils feature.
#[cfg_attr(not(feature = "test-utils"), allow(dead_code))]
pub async fn find_by_library_id(
    pool: &SqlitePool,
    library_id: LibraryId,
) -> Result<Vec<MediaItem>, ModelError> {
    sqlx::query_as!(
        MediaItem,
        "SELECT id AS \"id!: ItemId\", \
                library_id AS \"library_id!: LibraryId\", \
                path AS \"path!: String\", \
                size AS \"size!: i64\", \
                mtime AS \"mtime!: i64\", \
                missing_since AS \"missing_since?: i64\", \
                season_id AS \"season_id?: SeasonId\", \
                episode_number AS \"episode_number?: i64\", \
                album_id AS \"album_id?: AlbumId\", \
                track_number AS \"track_number?: i64\", \
                created_at AS \"created_at!: i64\", \
                updated_at AS \"updated_at!: i64\" \
         FROM media_items WHERE library_id = ?1 ORDER BY path",
        library_id
    )
    .fetch_all(pool)
    .await
    .map_err(ModelError::from)
}

/// Count media items in a library; `restriction` optionally excludes items whose
/// content rating exceeds the user's max, mirroring the browse predicate.
pub async fn count_by_library_id(
    pool: &SqlitePool,
    library_id: LibraryId,
    restriction: Option<&ContentRestriction>,
) -> Result<i64, ModelError> {
    let mut builder = QueryBuilder::<Sqlite>::new("SELECT COUNT(*) FROM media_items mi");
    push_content_rating_join(&mut builder, restriction, "mi.id");
    builder.push(" WHERE mi.library_id = ");
    builder.push_bind(library_id);
    push_content_rating_filter(&mut builder, restriction);

    let row: (i64,) = builder
        .build_query_as()
        .fetch_one(pool)
        .await
        .map_err(ModelError::from)?;
    Ok(row.0)
}

/// Batch-count media items per library in one query; libraries with zero items
/// are omitted from the map.
pub async fn counts_by_library_ids(
    pool: &SqlitePool,
    library_ids: &[LibraryId],
) -> Result<std::collections::HashMap<LibraryId, i64>, ModelError> {
    if library_ids.is_empty() {
        return Ok(std::collections::HashMap::new());
    }

    let mut builder = sqlx::QueryBuilder::new(
        "SELECT library_id, COUNT(*) FROM media_items WHERE library_id IN (",
    );
    let mut separated = builder.separated(", ");
    for id in library_ids {
        separated.push_bind(id.clone());
    }
    separated.push_unseparated(") GROUP BY library_id");

    let rows: Vec<(LibraryId, i64)> = builder
        .build_query_as()
        .fetch_all(pool)
        .await
        .map_err(ModelError::from)?;

    Ok(rows.into_iter().collect())
}

/// Count items present on disk (`missing_since IS NULL`) — a global admin count
/// with no content-rating filter.
pub async fn count_present(pool: &SqlitePool) -> Result<i64, ModelError> {
    let count = sqlx::query_scalar!(
        "SELECT COUNT(*) AS \"count!: i64\" FROM media_items WHERE missing_since IS NULL"
    )
    .fetch_one(pool)
    .await
    .map_err(ModelError::from)?;
    Ok(count)
}

/// Count media items currently missing from disk (`missing_since IS NOT NULL`).
pub async fn count_missing(pool: &SqlitePool) -> Result<i64, ModelError> {
    let count = sqlx::query_scalar!(
        "SELECT COUNT(*) AS \"count!: i64\" FROM media_items WHERE missing_since IS NOT NULL"
    )
    .fetch_one(pool)
    .await
    .map_err(ModelError::from)?;
    Ok(count)
}

/// Sum of `size` across present items (bytes); an empty table sums to 0, not NULL.
pub async fn sum_present_size(pool: &SqlitePool) -> Result<i64, ModelError> {
    let total = sqlx::query_scalar!(
        "SELECT COALESCE(SUM(size), 0) AS \"total!: i64\" \
         FROM media_items WHERE missing_since IS NULL"
    )
    .fetch_one(pool)
    .await
    .map_err(ModelError::from)?;
    Ok(total)
}

/// Per-library present-item count, present bytes, and missing count (the admin
/// Storage page); libraries with no items are omitted.
pub async fn size_by_library(
    pool: &SqlitePool,
) -> Result<std::collections::HashMap<LibraryId, (i64, i64, i64)>, ModelError> {
    struct LibrarySizeRow {
        library_id: LibraryId,
        present_count: i64,
        present_bytes: i64,
        missing_count: i64,
    }

    let rows = sqlx::query_as!(
        LibrarySizeRow,
        "SELECT library_id AS \"library_id!: LibraryId\",\n\
                SUM(CASE WHEN missing_since IS NULL THEN 1 ELSE 0 END) AS \"present_count!: i64\",\n\
                COALESCE(SUM(CASE WHEN missing_since IS NULL THEN size ELSE 0 END), 0) AS \"present_bytes!: i64\",\n\
                SUM(CASE WHEN missing_since IS NOT NULL THEN 1 ELSE 0 END) AS \"missing_count!: i64\"\n\
         FROM media_items GROUP BY library_id"
    )
    .fetch_all(pool)
    .await
    .map_err(ModelError::from)?;
    Ok(rows
        .into_iter()
        .map(|row| {
            (
                row.library_id,
                (row.present_count, row.present_bytes, row.missing_count),
            )
        })
        .collect())
}

pub async fn find_with_library_by_id(
    pool: &SqlitePool,
    id: ItemId,
) -> Result<MediaItemWithLibrary, ModelError> {
    sqlx::query_as!(
        MediaItemWithLibrary,
        "SELECT mi.id AS \"id!: ItemId\", \
                mi.library_id AS \"library_id!: LibraryId\", \
                mi.path AS \"path!: String\", \
                mi.size AS \"size!: i64\", \
                mi.mtime AS \"mtime!: i64\", \
                mi.season_id AS \"season_id?: SeasonId\", \
                mi.episode_number AS \"episode_number?: i64\", \
                mi.album_id AS \"album_id?: AlbumId\", \
                mi.track_number AS \"track_number?: i64\", \
                mi.created_at AS \"created_at!: i64\", \
                mi.updated_at AS \"updated_at!: i64\", \
                l.name AS \"library_name!: String\", \
                l.type AS \"library_type!: String\" \
         FROM media_items mi \
         JOIN libraries l ON l.id = mi.library_id \
         WHERE mi.id = ?1",
        id.clone()
    )
    .fetch_optional(pool)
    .await
    .map_err(ModelError::from)?
    .ok_or_else(|| ModelError::MediaItemNotFound(id.to_string()))
}

/// Update only size, mtime, and updated_at — used by the scanner on a changed
/// file. It deliberately leaves `missing_since`, the season link, provider match,
/// and manual overrides intact so a routine mtime change does not lose them.
// Used by this crate's tests only.
#[cfg_attr(not(test), allow(dead_code))]
pub async fn update_size_mtime(
    pool: &SqlitePool,
    write_actor: &WriteActorHandle,
    params: &UpdateSizeMtime,
) -> Result<MediaItem, ModelError> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| ModelError::DatabaseError(format!("system clock error: {e}")))?
        .as_secs() as i64;

    let rows = write_actor
        .update(
            WritePriority::Low,
            TableName::MediaItems,
            vec!["size", "mtime", "updated_at"],
            vec![
                SqlValue::integer(params.size),
                SqlValue::integer(params.mtime),
                SqlValue::integer(now),
            ],
            vec!["id"],
            vec![SqlValue::text(params.id.to_string())],
        )
        .await
        .map_err(ModelError::from)?;

    if rows == 0 {
        return Err(ModelError::MediaItemNotFound(params.id.to_string()));
    }

    find_by_id(pool, params.id.clone()).await
}

/// Set `missing_since` when a previously-known file is no longer on disk.
// Used by the api crate's tests via the test-utils feature.
#[cfg_attr(not(feature = "test-utils"), allow(dead_code))]
pub async fn mark_missing(
    pool: &SqlitePool,
    write_actor: &WriteActorHandle,
    id: ItemId,
    missing_since: i64,
) -> Result<MediaItem, ModelError> {
    let rows = write_actor
        .update(
            WritePriority::Low,
            TableName::MediaItems,
            vec!["missing_since", "updated_at"],
            vec![
                SqlValue::integer(missing_since),
                SqlValue::integer(missing_since),
            ],
            vec!["id"],
            vec![SqlValue::text(id.to_string())],
        )
        .await
        .map_err(ModelError::from)?;

    if rows == 0 {
        return Err(ModelError::MediaItemNotFound(id.to_string()));
    }

    find_by_id(pool, id).await
}

/// Update size and mtime; returns the updated row or `MediaItemNotFound`.
// Used by this crate's tests only.
#[cfg_attr(not(test), allow(dead_code))]
pub async fn update(
    pool: &SqlitePool,
    write_actor: &WriteActorHandle,
    params: &UpdateMediaItem,
) -> Result<MediaItem, ModelError> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| ModelError::DatabaseError(format!("system clock error: {e}")))?
        .as_secs() as i64;

    let rows = write_actor
        .update(
            WritePriority::Low,
            TableName::MediaItems,
            vec!["size", "mtime", "updated_at"],
            vec![
                SqlValue::integer(params.size),
                SqlValue::integer(params.mtime),
                SqlValue::integer(now),
            ],
            vec!["id"],
            vec![SqlValue::text(params.id.to_string())],
        )
        .await
        .map_err(ModelError::from)?;

    if rows == 0 {
        return Err(ModelError::MediaItemNotFound(params.id.to_string()));
    }

    find_by_id(pool, params.id.clone()).await
}

/// Delete a media item; returns `Ok` whether or not a row matched.
// Used by this crate's tests only.
#[cfg_attr(not(test), allow(dead_code))]
pub async fn delete(write_actor: &WriteActorHandle, id: ItemId) -> Result<(), ModelError> {
    write_actor
        .delete(
            WritePriority::High,
            TableName::MediaItems,
            vec!["id"],
            vec![SqlValue::text(id.to_string())],
        )
        .await
        .map_err(ModelError::from)?;

    Ok(())
}

/// Load media items by id in no particular order; empty `ids` skips the query.
/// Used by the favorites listing to batch-load after ordering ids by recency.
pub async fn find_by_ids(pool: &SqlitePool, ids: &[ItemId]) -> Result<Vec<MediaItem>, ModelError> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }

    // SQLite's default host-parameter limit is 999; chunk below it so a large
    // favorites/progress batch cannot fail with "too many SQL variables".
    const CHUNK: usize = 500;
    let mut out = Vec::with_capacity(ids.len());
    for chunk in ids.chunks(CHUNK) {
        let mut builder = QueryBuilder::new(
            "SELECT id, library_id, path, size, mtime, missing_since, season_id, \
                        episode_number, album_id, track_number, created_at, updated_at \
                 FROM media_items WHERE id IN (",
        );
        let mut separated = builder.separated(", ");
        for id in chunk {
            separated.push_bind(id.clone());
        }
        separated.push_unseparated(")");
        out.extend(
            builder
                .build_query_as::<MediaItem>()
                .fetch_all(pool)
                .await
                .map_err(ModelError::from)?,
        );
    }
    Ok(out)
}

// Batch operations — each manages its own transaction; one transaction per batch
// amortises the per-row fsync that dominates cold-start scans.

/// Bulk-insert items in one transaction. `INSERT OR IGNORE` skips a row that
/// violates a unique constraint instead of aborting the batch; returns the
/// rows actually inserted (`id`, `path`).
pub async fn insert_batch(
    write_actor: &WriteActorHandle,
    items: &[NewMediaItem],
) -> Result<Vec<InsertedMediaItem>, ModelError> {
    if items.is_empty() {
        return Ok(Vec::new());
    }

    let (tx, rx) = oneshot::channel();
    write_actor
        .send_low(WriteCommand::InsertBatch {
            items: items.to_vec(),
            reply: tx,
        })
        .await
        .map_err(ModelError::from)?;
    rx.await
        .map_err(|_| ModelError::WriteUnavailable("write actor stopped".to_string()))?
        .map_err(ModelError::from)
}

/// Bulk-update size, mtime and captured file identity; all statements share one
/// transaction so the fsync is amortised across every row.
pub async fn update_size_mtime_batch(
    write_actor: &WriteActorHandle,
    updates: &[ScanItemUpdate],
) -> Result<(), ModelError> {
    if updates.is_empty() {
        return Ok(());
    }

    let (tx, rx) = oneshot::channel();
    write_actor
        .send_low(WriteCommand::UpdateSizeMtimeBatch {
            updates: updates.to_vec(),
            reply: tx,
        })
        .await
        .map_err(ModelError::from)?;
    rx.await
        .map_err(|_| ModelError::WriteUnavailable("write actor stopped".to_string()))?
        .map_err(ModelError::from)?;
    Ok(())
}

/// Update missing rows onto their renamed/moved file in one transaction.
pub async fn relink_items_batch(
    write_actor: &WriteActorHandle,
    updates: &[RelinkMediaItem],
) -> Result<u64, ModelError> {
    if updates.is_empty() {
        return Ok(0);
    }
    let (tx, rx) = oneshot::channel();
    write_actor
        .send_low(WriteCommand::RelinkBatch {
            updates: updates.to_vec(),
            reply: tx,
        })
        .await
        .map_err(ModelError::from)?;
    rx.await
        .map_err(|_| ModelError::WriteUnavailable("write actor stopped".to_string()))?
        .map_err(ModelError::from)
}

/// Replace the persisted present-file collision list for one library.
pub async fn replace_scan_collisions(
    write_actor: &WriteActorHandle,
    library_id: LibraryId,
    collisions: &[NewScanCollision],
) -> Result<u64, ModelError> {
    let (tx, rx) = oneshot::channel();
    write_actor
        .send_low(WriteCommand::ReplaceScanCollisions {
            library_id,
            collisions: collisions.to_vec(),
            reply: tx,
        })
        .await
        .map_err(ModelError::from)?;
    rx.await
        .map_err(|_| ModelError::WriteUnavailable("write actor stopped".to_string()))?
        .map_err(ModelError::from)
}

/// Bulk-clear `missing_since` for many media items (files reappeared).
pub async fn clear_missing_batch(
    write_actor: &WriteActorHandle,
    ids: &[ItemId],
) -> Result<(), ModelError> {
    if ids.is_empty() {
        return Ok(());
    }

    let (tx, rx) = oneshot::channel();
    write_actor
        .send_low(WriteCommand::ClearMissingBatch {
            item_ids: ids.to_vec(),
            reply: tx,
        })
        .await
        .map_err(ModelError::from)?;
    rx.await
        .map_err(|_| ModelError::WriteUnavailable("write actor stopped".to_string()))?
        .map_err(ModelError::from)?;
    Ok(())
}

/// Bulk-set `missing_since` for many media items (files gone missing).
pub async fn mark_missing_batch(
    write_actor: &WriteActorHandle,
    ids: &[ItemId],
    missing_since: i64,
) -> Result<(), ModelError> {
    if ids.is_empty() {
        return Ok(());
    }

    let (tx, rx) = oneshot::channel();
    write_actor
        .send_low(WriteCommand::MarkMissingBatch {
            item_ids: ids.to_vec(),
            missing_since,
            reply: tx,
        })
        .await
        .map_err(ModelError::from)?;
    rx.await
        .map_err(|_| ModelError::WriteUnavailable("write actor stopped".to_string()))?
        .map_err(ModelError::from)?;
    Ok(())
}
/// The two content ratings that decide whether an item may be served: its own
/// and, for an episode, its show's (series are rated at show level, so an
/// item-only check misses a restricted show's episodes).
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct RestrictionRatings {
    pub item_rating: Option<String>,
    pub show_rating: Option<String>,
}
