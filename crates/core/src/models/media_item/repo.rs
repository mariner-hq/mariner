use super::model::{
    FindByAlbumIdPaginated, FindByArtistIdPaginated, FindByGenrePaginated, FindByPersonPaginated,
    FindBySeasonIdPaginated, FindByShowIdPaginated, FindPaginated, LinkToAlbumParams,
    LinkToSeasonParams, MediaItem, MediaItemWithLibrary, NewMediaItem, NextEpisodeParams,
    ScanPreload, SearchByTitle, UpdateMediaItem, UpdateSizeMtime,
};
use crate::domain::{AlbumId, ArtistId, ItemId, LibraryId, SeasonId, ShowId};
use crate::models::error::ModelError;
use crate::models::media_metadata::{push_content_rating_filter, push_content_rating_join};
use crate::models::tv_season;
use crate::parental::ContentRestriction;
use sqlx::{QueryBuilder, Sqlite, SqlitePool};

/// Maximum rows per batch INSERT statement.
///
/// Derived from SQLite's `SQLITE_MAX_VARIABLE_NUMBER` (32,766 since v3.32.0),
/// divided by 10 bind-parameters per row, with comfortable headroom.
/// Verified against the bundled SQLite 3.51.3 shipped by `libsqlite3-sys` 0.37.
const BATCH_CHUNK_SIZE: usize = 2_000;

// ---------------------------------------------------------------------------
// MediaItem repository functions
// ---------------------------------------------------------------------------

/// Insert a new media item and return the full row with its generated id.
pub async fn insert(pool: &SqlitePool, new: &NewMediaItem) -> Result<MediaItem, ModelError> {
    let id = ItemId::new();
    sqlx::query_as::<_, MediaItem>(
        "INSERT INTO media_items (id, library_id, path, size, mtime, created_at, updated_at, \
                                   season_id, episode_number, album_id, track_number) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11) \
             RETURNING id, library_id, path, size, mtime, missing_since, season_id, \
                       episode_number, album_id, track_number, created_at, updated_at",
    )
    .bind(id)
    .bind(new.library_id())
    .bind(new.path())
    .bind(new.size())
    .bind(new.mtime())
    .bind(new.created_at())
    .bind(new.updated_at())
    .bind(new.season_id())
    .bind(new.episode_number())
    .bind(new.album_id())
    .bind(new.track_number())
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find a media item by its id.
pub async fn find_by_id(pool: &SqlitePool, id: ItemId) -> Result<MediaItem, ModelError> {
    sqlx::query_as::<_, MediaItem>(
        "SELECT id, library_id, path, size, mtime, missing_since, season_id, \
                    episode_number, album_id, track_number, created_at, updated_at \
             FROM media_items WHERE id = ?1",
    )
    .bind(id.clone())
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?
    .ok_or_else(|| ModelError::MediaItemNotFound(id.to_string()))
}

/// Return the library a media item belongs to — a single-column lookup for
/// scope checks that do not need the full row (MAR-036 guest sharing).
/// Returns `MediaItemNotFound` when the item does not exist.
pub async fn find_library_id(pool: &SqlitePool, id: ItemId) -> Result<LibraryId, ModelError> {
    sqlx::query_as::<_, (LibraryId,)>("SELECT library_id FROM media_items WHERE id = ?1")
        .bind(id.clone())
        .fetch_optional(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?
        .map(|(library_id,)| library_id)
        .ok_or_else(|| ModelError::MediaItemNotFound(id.to_string()))
}

/// Find a media item by its path and library id (used after insert to retrieve the row).
pub async fn find_by_path_and_library(
    pool: &SqlitePool,
    path: &str,
    library_id: LibraryId,
) -> Result<MediaItem, ModelError> {
    sqlx::query_as::<_, MediaItem>(
        "SELECT id, library_id, path, size, mtime, missing_since, season_id, \
                    episode_number, album_id, track_number, created_at, updated_at \
             FROM media_items WHERE path = ?1 AND library_id = ?2",
    )
    .bind(path)
    .bind(library_id.clone())
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?
    .ok_or_else(|| ModelError::MediaItemNotFound(format!("{path} in library {library_id}")))
}

/// Preload scan-relevant data (id, size, mtime, missing_since) for every
/// media item in a library, keyed by path. Used by the scanner to avoid
/// per-file DB lookups.
pub async fn find_scan_preload_by_library_id(
    pool: &SqlitePool,
    library_id: LibraryId,
) -> Result<Vec<ScanPreload>, ModelError> {
    sqlx::query_as::<_, (ItemId, String, i64, i64, Option<i64>)>(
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
    library_id: LibraryId,
) -> Result<Vec<MediaItem>, ModelError> {
    sqlx::query_as::<_, MediaItem>(
        "SELECT id, library_id, path, size, mtime, missing_since, season_id, \
                    episode_number, album_id, track_number, created_at, updated_at \
             FROM media_items WHERE library_id = ?1 ORDER BY path",
    )
    .bind(library_id)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find media items in a library with offset/limit pagination, ordered by path.
///
/// `restriction` (MAR-034) optionally excludes items whose content rating
/// exceeds the user's maximum; `None` lists everything.
pub async fn find_by_library_id_paginated(
    pool: &SqlitePool,
    params: &FindPaginated,
    restriction: Option<&ContentRestriction>,
) -> Result<Vec<MediaItem>, ModelError> {
    let mut builder = QueryBuilder::<Sqlite>::new(
        "SELECT mi.id, mi.library_id, mi.path, mi.size, mi.mtime, mi.missing_since, \
                    mi.season_id, mi.episode_number, mi.album_id, mi.track_number, \
                    mi.created_at, mi.updated_at \
             FROM media_items mi",
    );

    // Join media_metadata when needed for sort or content-rating filter.
    // Both paths use the same alias `mm` — add it once.
    let needs_mm = matches!(
        params.sort,
        super::model::LibraryItemSort::Title | super::model::LibraryItemSort::Year
    ) || restriction.is_some();
    if needs_mm {
        builder.push(" LEFT JOIN media_metadata mm ON mm.media_item_id = mi.id");
    }

    builder.push(" WHERE mi.library_id = ");
    builder.push_bind(params.library_id.clone());
    push_content_rating_filter(&mut builder, restriction);
    match params.sort {
        super::model::LibraryItemSort::Added => {
            builder.push(" ORDER BY mi.created_at DESC, mi.id DESC ");
        }
        super::model::LibraryItemSort::Title => {
            builder.push(" ORDER BY mm.title ASC NULLS LAST, mi.id ");
        }
        super::model::LibraryItemSort::Year => {
            builder.push(" ORDER BY mm.year DESC NULLS LAST, mi.id ");
        }
    }
    builder.push("LIMIT ");
    builder.push_bind(params.limit);
    builder.push(" OFFSET ");
    builder.push_bind(params.offset);

    builder
        .build_query_as::<MediaItem>()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find media items tagged with a given genre, with offset/limit pagination.
///
/// Joins `media_items` with `media_item_genres` and returns full `MediaItem`
/// structs ordered by path. This avoids an N+1 ID→item fetch when building
/// API responses. `restriction` (MAR-034) optionally filters by content rating.
pub async fn find_by_genre_id_paginated(
    pool: &SqlitePool,
    params: &FindByGenrePaginated,
    restriction: Option<&ContentRestriction>,
) -> Result<Vec<MediaItem>, ModelError> {
    let mut builder = QueryBuilder::<Sqlite>::new(
        "SELECT mi.id, mi.library_id, mi.path, mi.size, mi.mtime, \
                    mi.missing_since, mi.season_id, mi.episode_number, \
                    mi.album_id, mi.track_number, mi.created_at, mi.updated_at \
             FROM media_items mi \
             JOIN media_item_genres mig ON mig.media_item_id = mi.id",
    );
    push_content_rating_join(&mut builder, restriction, "mi.id");
    builder.push(" WHERE mig.genre_id = ");
    builder.push_bind(params.genre_id.clone());
    push_content_rating_filter(&mut builder, restriction);
    builder.push(" ORDER BY mi.path LIMIT ");
    builder.push_bind(params.limit);
    builder.push(" OFFSET ");
    builder.push_bind(params.offset);

    builder
        .build_query_as::<MediaItem>()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find distinct media items a person is credited in (cast or crew), paginated.
///
/// Uses UNION to collect media_item_ids from both cast and crew tables,
/// then joins to media_items to return full rows ordered by path.
/// `restriction` (MAR-034) optionally filters by content rating.
pub async fn find_by_person_id_paginated(
    pool: &SqlitePool,
    params: &FindByPersonPaginated,
    restriction: Option<&ContentRestriction>,
) -> Result<Vec<MediaItem>, ModelError> {
    let mut builder = QueryBuilder::<Sqlite>::new(
        "SELECT mi.id, mi.library_id, mi.path, mi.size, mi.mtime, \
                    mi.missing_since, mi.season_id, mi.episode_number, \
                    mi.album_id, mi.track_number, mi.created_at, mi.updated_at \
             FROM media_items mi",
    );
    push_content_rating_join(&mut builder, restriction, "mi.id");
    builder.push(
        " WHERE mi.id IN ( \
                 SELECT media_item_id FROM media_item_cast WHERE person_id = ",
    );
    builder.push_bind(params.person_id.clone());
    builder.push(
        " UNION \
                 SELECT media_item_id FROM media_item_crew WHERE person_id = ",
    );
    builder.push_bind(params.person_id.clone());
    builder.push(" )");
    push_content_rating_filter(&mut builder, restriction);
    builder.push(" ORDER BY mi.path LIMIT ");
    builder.push_bind(params.limit);
    builder.push(" OFFSET ");
    builder.push_bind(params.offset);

    builder
        .build_query_as::<MediaItem>()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Count media items in a library.
///
/// `restriction` (MAR-034) optionally excludes items whose content rating
/// exceeds the user's maximum, mirroring [`find_by_library_id_paginated`].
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
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.0)
}

/// Batch-count media items per library — one query instead of N.
///
/// Returns a map from library_id → count. Libraries with zero items are
/// omitted from the result.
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
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(rows.into_iter().collect())
}

/// Search media items by title substring, optionally filtered by library type.
///
/// Joins through `media_metadata` and `libraries` to match against the
/// effective metadata title (not the raw filename). Uses simple
/// `LIKE '%query%'` matching — not FTS5 (deferred to a future task).
/// `restriction` (MAR-034) optionally filters by content rating.
pub async fn search_by_title(
    pool: &SqlitePool,
    params: &SearchByTitle<'_>,
    restriction: Option<&ContentRestriction>,
) -> Result<Vec<MediaItem>, ModelError> {
    let mut builder = QueryBuilder::<Sqlite>::new(
        "SELECT mi.id, mi.library_id, mi.path, mi.size, mi.mtime, \
                    mi.missing_since, mi.season_id, mi.episode_number, \
                    mi.album_id, mi.track_number, \
                    mi.created_at, mi.updated_at \
             FROM media_items mi \
             JOIN media_metadata mm ON mm.media_item_id = mi.id \
             JOIN libraries l ON l.id = mi.library_id \
             WHERE mm.title LIKE '%' || ",
    );
    builder.push_bind(params.query);
    builder.push(" || '%' AND (");
    builder.push_bind(params.media_type);
    builder.push(" IS NULL OR l.type = ");
    builder.push_bind(params.media_type);
    builder.push(")");
    push_content_rating_filter(&mut builder, restriction);
    builder.push(" ORDER BY mm.title LIMIT ");
    builder.push_bind(params.limit);
    builder.push(" OFFSET ");
    builder.push_bind(params.offset);

    builder
        .build_query_as::<MediaItem>()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Count media items matching a title search, optionally filtered by library type.
pub async fn count_search_by_title(
    pool: &SqlitePool,
    query: &str,
    media_type: Option<&str>,
    restriction: Option<&ContentRestriction>,
) -> Result<i64, ModelError> {
    let mut builder = QueryBuilder::<Sqlite>::new(
        "SELECT COUNT(*) \
             FROM media_items mi \
             JOIN media_metadata mm ON mm.media_item_id = mi.id \
             JOIN libraries l ON l.id = mi.library_id \
             WHERE mm.title LIKE '%' || ",
    );
    builder.push_bind(query);
    builder.push(" || '%' AND (");
    builder.push_bind(media_type);
    builder.push(" IS NULL OR l.type = ");
    builder.push_bind(media_type);
    builder.push(")");
    push_content_rating_filter(&mut builder, restriction);

    let row: (i64,) = builder
        .build_query_as()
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
    library_id: LibraryId,
) -> Result<Vec<String>, ModelError> {
    let rows: Vec<(String,)> = sqlx::query_as("SELECT path FROM media_items WHERE library_id = ?1")
        .bind(library_id)
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(rows.into_iter().map(|r| r.0).collect())
}

/// Find items in a library that need enrichment (no metadata, or metadata
/// flagged `needs_review`). Pushes the filter into SQL with a LEFT JOIN so
/// large libraries (50k+ items) don't materialise in memory.
pub async fn find_enrichable_by_library_id(
    pool: &SqlitePool,
    library_id: LibraryId,
) -> Result<Vec<MediaItem>, ModelError> {
    sqlx::query_as::<_, MediaItem>(
        "SELECT mi.id, mi.library_id, mi.path, mi.size, mi.mtime, \
                    mi.missing_since, mi.season_id, mi.episode_number, \
                    mi.album_id, mi.track_number, mi.created_at, mi.updated_at \
             FROM media_items mi \
             LEFT JOIN media_metadata mm ON mm.media_item_id = mi.id \
             WHERE mi.library_id = ?1 \
               AND mi.missing_since IS NULL \
               AND mm.media_item_id IS NULL",
    )
    .bind(library_id)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find a media item with its library name and type via JOIN.
pub async fn find_with_library_by_id(
    pool: &SqlitePool,
    id: ItemId,
) -> Result<MediaItemWithLibrary, ModelError> {
    sqlx::query_as::<_, MediaItemWithLibrary>(
        "SELECT mi.id, mi.library_id, mi.path, mi.size, mi.mtime, \
                    mi.season_id, mi.episode_number, \
                    mi.album_id, mi.track_number, \
                    mi.created_at, mi.updated_at, \
                    l.name AS library_name, l.type AS library_type \
             FROM media_items mi \
             JOIN libraries l ON l.id = mi.library_id \
             WHERE mi.id = ?1",
    )
    .bind(id.clone())
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?
    .ok_or_else(|| ModelError::MediaItemNotFound(id.to_string()))
}

/// Update only the size, mtime, and updated_at of a media item.
///
/// Used by the scanner when a file's size or mtime has changed (MAR-005).
/// Does **not** touch any other columns — in particular, it does not modify
/// `missing_since`, `season_id`, `episode_number`, or any metadata-related
/// data, so a re-encoded file's TV season link, provider match, and manual
/// overrides survive a routine mtime change.
pub async fn update_size_mtime(
    pool: &SqlitePool,
    params: &UpdateSizeMtime,
) -> Result<MediaItem, ModelError> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| ModelError::DatabaseError(format!("system clock error: {e}")))?
        .as_secs() as i64;

    let result =
        sqlx::query("UPDATE media_items SET size = ?1, mtime = ?2, updated_at = ?3 WHERE id = ?4")
            .bind(params.size)
            .bind(params.mtime)
            .bind(now)
            .bind(params.id.clone())
            .execute(pool)
            .await
            .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    if result.rows_affected() == 0 {
        return Err(ModelError::MediaItemNotFound(params.id.to_string()));
    }

    find_by_id(pool, params.id.clone()).await
}

/// Set `missing_since` on a media item. Called by the scanner when a
/// previously-known file is no longer found on disk.
pub async fn mark_missing(
    pool: &SqlitePool,
    id: ItemId,
    missing_since: i64,
) -> Result<MediaItem, ModelError> {
    let result =
        sqlx::query("UPDATE media_items SET missing_since = ?1, updated_at = ?2 WHERE id = ?3")
            .bind(missing_since)
            .bind(missing_since)
            .bind(id.clone())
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
pub async fn clear_missing(pool: &SqlitePool, id: ItemId) -> Result<MediaItem, ModelError> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| ModelError::DatabaseError(format!("system clock error: {e}")))?
        .as_secs() as i64;

    let result =
        sqlx::query("UPDATE media_items SET missing_since = NULL, updated_at = ?1 WHERE id = ?2")
            .bind(now)
            .bind(id.clone())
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
pub async fn update(pool: &SqlitePool, params: &UpdateMediaItem) -> Result<MediaItem, ModelError> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| ModelError::DatabaseError(format!("system clock error: {e}")))?
        .as_secs() as i64;

    let result =
        sqlx::query("UPDATE media_items SET size = ?1, mtime = ?2, updated_at = ?3 WHERE id = ?4")
            .bind(params.size)
            .bind(params.mtime)
            .bind(now)
            .bind(params.id.clone())
            .execute(pool)
            .await
            .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    if result.rows_affected() == 0 {
        return Err(ModelError::MediaItemNotFound(params.id.to_string()));
    }

    find_by_id(pool, params.id.clone()).await
}

/// Delete a media item by its id.
/// Returns `Ok(())` whether or not a matching row existed.
pub async fn delete(pool: &SqlitePool, id: ItemId) -> Result<(), ModelError> {
    sqlx::query("DELETE FROM media_items WHERE id = ?1")
        .bind(id)
        .execute(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(())
}

/// Link a media item to a TV season and set its episode number (MAR-017).
///
/// Sets both `season_id` and `episode_number` in a single update. Validates
/// that the season exists before performing the write — a nonexistent
/// `season_id` returns `TvSeasonNotFound`. Returns the updated row on
/// success, or `MediaItemNotFound` if no `media_items` row matches.
/// Link a media item to a season and episode (MAR-017).
///
/// Accepts an explicit `&mut Transaction` to support atomic enrichment
/// writes (MAR-024).
pub async fn link_to_season(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    params: &LinkToSeasonParams,
) -> Result<MediaItem, ModelError> {
    // Validate that the season exists before touching media_items.
    tv_season::find_by_id(&mut **tx, params.season_id.clone()).await?;

    let now = crate::util::now_secs()?;

    sqlx::query_as::<_, MediaItem>(
        "UPDATE media_items SET season_id = ?1, episode_number = ?2, updated_at = ?3 \
             WHERE id = ?4 \
             RETURNING id, library_id, path, size, mtime, missing_since, \
                       season_id, episode_number, album_id, track_number, \
                       created_at, updated_at",
    )
    .bind(params.season_id.clone())
    .bind(params.episode_number)
    .bind(now)
    .bind(params.id.clone())
    .fetch_optional(&mut **tx)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?
    .ok_or_else(|| ModelError::MediaItemNotFound(params.id.to_string()))
}

/// Link a media item to an album and set its track number (MAR-018).
///
/// Accepts an explicit `&mut Transaction` to support atomic enrichment
/// writes (MAR-024).
pub async fn link_to_album(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    params: &LinkToAlbumParams,
) -> Result<MediaItem, ModelError> {
    // Validate that the album exists before touching media_items.
    crate::models::album::find_by_id(&mut **tx, params.album_id.clone()).await?;

    let now = crate::util::now_secs()?;

    sqlx::query_as::<_, MediaItem>(
        "UPDATE media_items SET album_id = ?1, track_number = ?2, updated_at = ?3 \
             WHERE id = ?4 \
             RETURNING id, library_id, path, size, mtime, missing_since, \
                       season_id, episode_number, album_id, track_number, \
                       created_at, updated_at",
    )
    .bind(params.album_id.clone())
    .bind(params.track_number)
    .bind(now)
    .bind(params.id.clone())
    .fetch_optional(&mut **tx)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?
    .ok_or_else(|| ModelError::MediaItemNotFound(params.id.to_string()))
}

/// Pool-based convenience wrapper for [`link_to_album`] — opens and commits
/// a short-lived transaction.
#[cfg(any(test, feature = "test-utils"))]
pub async fn link_to_album_via_pool(
    pool: &SqlitePool,
    params: &LinkToAlbumParams,
) -> Result<MediaItem, ModelError> {
    let mut tx = pool
        .begin()
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    let item = link_to_album(&mut tx, params).await?;
    tx.commit()
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(item)
}

/// Pool-based convenience wrapper for [`link_to_season`].
#[cfg(any(test, feature = "test-utils"))]
pub async fn link_to_season_via_pool(
    pool: &SqlitePool,
    params: &LinkToSeasonParams,
) -> Result<MediaItem, ModelError> {
    let mut tx = pool
        .begin()
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    let item = link_to_season(&mut tx, params).await?;
    tx.commit()
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(item)
}

/// Find all media items (episodes) belonging to a season, ordered by episode number.
///
/// Loads every row for the given season without pagination — fine for repository
/// callers but a production TV-browsing endpoint should use a paginated variant
/// (to be added when TV endpoints are built).
pub async fn find_by_season_id(
    pool: &SqlitePool,
    season_id: SeasonId,
) -> Result<Vec<MediaItem>, ModelError> {
    sqlx::query_as::<_, MediaItem>(
        "SELECT id, library_id, path, size, mtime, missing_since, season_id, \
                    episode_number, album_id, track_number, created_at, updated_at \
             FROM media_items WHERE season_id = ?1 ORDER BY episode_number",
    )
    .bind(season_id)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find all media items belonging to episodes across all seasons of a show.
///
/// Joins through `tv_seasons` to resolve the show → seasons → episodes
/// relationship. Ordered by season_number, then episode_number.
///
/// Only returns episodes that have been linked to a season — items with
/// `season_id = NULL` (unlinked files) are excluded.
///
/// Loads every episode for every season without pagination — fine for repository
/// callers but a production TV-browsing endpoint should use a paginated variant
/// (to be added when TV endpoints are built).
pub async fn find_by_show_id(
    pool: &SqlitePool,
    show_id: ShowId,
) -> Result<Vec<MediaItem>, ModelError> {
    sqlx::query_as::<_, MediaItem>(
        "SELECT mi.id, mi.library_id, mi.path, mi.size, mi.mtime, \
                    mi.missing_since, mi.season_id, mi.episode_number, \
                    mi.album_id, mi.track_number, \
                    mi.created_at, mi.updated_at \
             FROM media_items mi \
             JOIN tv_seasons ts ON ts.id = mi.season_id \
             WHERE ts.show_id = ?1 \
             ORDER BY ts.season_number, mi.episode_number",
    )
    .bind(show_id)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find the next episode after the given (season_number, episode_number)
/// point within a show — MAR-025 "next up".
///
/// Resolves within the same season first (the next higher episode number),
/// falling back to the first episode of the next season (the lowest-numbered
/// season with a higher season number). Returns `None` when the given
/// episode is the last one of the show. Episodes with a NULL episode number
/// are excluded by the comparison.
///
/// Pure sequence resolution — it does not consult `playback_state`; the
/// caller (playback service) decides when an episode is "next up" (i.e. its
/// predecessor was completed).
pub async fn find_next_after_episode(
    pool: &SqlitePool,
    params: &NextEpisodeParams,
) -> Result<Option<MediaItem>, ModelError> {
    sqlx::query_as::<_, MediaItem>(
        "SELECT mi.id, mi.library_id, mi.path, mi.size, mi.mtime, \
                    mi.missing_since, mi.season_id, mi.episode_number, \
                    mi.album_id, mi.track_number, \
                    mi.created_at, mi.updated_at \
         FROM media_items mi \
         JOIN tv_seasons ts ON ts.id = mi.season_id \
         WHERE ts.show_id = ?1 \
           AND (ts.season_number > ?2 OR (ts.season_number = ?2 AND mi.episode_number > ?3)) \
         ORDER BY ts.season_number, mi.episode_number \
         LIMIT 1",
    )
    .bind(params.show_id.clone())
    .bind(params.season_number)
    .bind(params.episode_number)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find all media items (episodes) belonging to a season, paginated and
/// ordered by episode number — the TV-browsing variant of
/// [`find_by_season_id`] (MAR-017). `restriction` (MAR-034) optionally
/// filters by content rating.
pub async fn find_by_season_id_paginated(
    pool: &SqlitePool,
    params: &FindBySeasonIdPaginated,
    restriction: Option<&ContentRestriction>,
) -> Result<Vec<MediaItem>, ModelError> {
    let mut builder = QueryBuilder::<Sqlite>::new(
        "SELECT mi.id, mi.library_id, mi.path, mi.size, mi.mtime, \
                    mi.missing_since, mi.season_id, mi.episode_number, \
                    mi.album_id, mi.track_number, mi.created_at, mi.updated_at \
             FROM media_items mi",
    );
    push_content_rating_join(&mut builder, restriction, "mi.id");
    builder.push(" WHERE mi.season_id = ");
    builder.push_bind(params.season_id.clone());
    push_content_rating_filter(&mut builder, restriction);
    builder.push(" ORDER BY mi.episode_number LIMIT ");
    builder.push_bind(params.limit);
    builder.push(" OFFSET ");
    builder.push_bind(params.offset);

    builder
        .build_query_as::<MediaItem>()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Count episodes linked to a season.
/// `restriction` (MAR-034) optionally filters by content rating.
pub async fn count_by_season_id(
    pool: &SqlitePool,
    season_id: SeasonId,
    restriction: Option<&ContentRestriction>,
) -> Result<i64, ModelError> {
    let mut builder = QueryBuilder::<Sqlite>::new("SELECT COUNT(*) FROM media_items mi");
    push_content_rating_join(&mut builder, restriction, "mi.id");
    builder.push(" WHERE mi.season_id = ");
    builder.push_bind(season_id);
    push_content_rating_filter(&mut builder, restriction);

    let row: (i64,) = builder
        .build_query_as()
        .fetch_one(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.0)
}

/// Find all episodes across every season of a show, paginated and ordered by
/// season number then episode number — the TV-browsing variant of
/// [`find_by_show_id`] (MAR-017). `restriction` (MAR-034) optionally filters
/// by content rating.
pub async fn find_by_show_id_paginated(
    pool: &SqlitePool,
    params: &FindByShowIdPaginated,
    restriction: Option<&ContentRestriction>,
) -> Result<Vec<MediaItem>, ModelError> {
    let mut builder = QueryBuilder::<Sqlite>::new(
        "SELECT mi.id, mi.library_id, mi.path, mi.size, mi.mtime, \
                    mi.missing_since, mi.season_id, mi.episode_number, \
                    mi.album_id, mi.track_number, \
                    mi.created_at, mi.updated_at \
             FROM media_items mi \
             JOIN tv_seasons ts ON ts.id = mi.season_id",
    );
    push_content_rating_join(&mut builder, restriction, "mi.id");
    builder.push(" WHERE ts.show_id = ");
    builder.push_bind(params.show_id.clone());
    push_content_rating_filter(&mut builder, restriction);
    builder.push(" ORDER BY ts.season_number, mi.episode_number LIMIT ");
    builder.push_bind(params.limit);
    builder.push(" OFFSET ");
    builder.push_bind(params.offset);

    builder
        .build_query_as::<MediaItem>()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Count episodes across every season of a show.
/// `restriction` (MAR-034) optionally filters by content rating.
pub async fn count_by_show_id(
    pool: &SqlitePool,
    show_id: ShowId,
    restriction: Option<&ContentRestriction>,
) -> Result<i64, ModelError> {
    let mut builder = QueryBuilder::<Sqlite>::new(
        "SELECT COUNT(*) FROM media_items mi \
         JOIN tv_seasons ts ON ts.id = mi.season_id",
    );
    push_content_rating_join(&mut builder, restriction, "mi.id");
    builder.push(" WHERE ts.show_id = ");
    builder.push_bind(show_id);
    push_content_rating_filter(&mut builder, restriction);

    let row: (i64,) = builder
        .build_query_as()
        .fetch_one(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.0)
}

/// Batch-count episodes per show — one query instead of N.
///
/// Returns a map from show_id → count. Shows with zero episodes are omitted
/// from the result.
pub async fn counts_by_show_ids(
    pool: &SqlitePool,
    show_ids: &[ShowId],
) -> Result<std::collections::HashMap<ShowId, i64>, ModelError> {
    if show_ids.is_empty() {
        return Ok(std::collections::HashMap::new());
    }

    let mut builder = QueryBuilder::new(
        "SELECT ts.show_id, COUNT(*) FROM media_items mi \
         JOIN tv_seasons ts ON ts.id = mi.season_id WHERE ts.show_id IN (",
    );
    let mut separated = builder.separated(", ");
    for id in show_ids {
        separated.push_bind(id.clone());
    }
    separated.push_unseparated(") GROUP BY ts.show_id");

    let rows: Vec<(ShowId, i64)> = builder
        .build_query_as()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(rows.into_iter().collect())
}

/// Find all tracks of an album, paginated and ordered by track number — the
/// music-browsing surface for MAR-018. `restriction` (MAR-034) optionally
/// filters by content rating (music ratings are always NULL, so this is a
/// no-op for music in practice).
pub async fn find_by_album_id_paginated(
    pool: &SqlitePool,
    params: &FindByAlbumIdPaginated,
    restriction: Option<&ContentRestriction>,
) -> Result<Vec<MediaItem>, ModelError> {
    let mut builder = QueryBuilder::<Sqlite>::new(
        "SELECT mi.id, mi.library_id, mi.path, mi.size, mi.mtime, \
                    mi.missing_since, mi.season_id, mi.episode_number, \
                    mi.album_id, mi.track_number, mi.created_at, mi.updated_at \
             FROM media_items mi",
    );
    push_content_rating_join(&mut builder, restriction, "mi.id");
    builder.push(" WHERE mi.album_id = ");
    builder.push_bind(params.album_id.clone());
    push_content_rating_filter(&mut builder, restriction);
    builder.push(" ORDER BY mi.track_number LIMIT ");
    builder.push_bind(params.limit);
    builder.push(" OFFSET ");
    builder.push_bind(params.offset);

    builder
        .build_query_as::<MediaItem>()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Count tracks in an album.
/// `restriction` (MAR-034) optionally filters by content rating.
pub async fn count_by_album_id(
    pool: &SqlitePool,
    album_id: AlbumId,
    restriction: Option<&ContentRestriction>,
) -> Result<i64, ModelError> {
    let mut builder = QueryBuilder::<Sqlite>::new("SELECT COUNT(*) FROM media_items mi");
    push_content_rating_join(&mut builder, restriction, "mi.id");
    builder.push(" WHERE mi.album_id = ");
    builder.push_bind(album_id);
    push_content_rating_filter(&mut builder, restriction);

    let row: (i64,) = builder
        .build_query_as()
        .fetch_one(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.0)
}

/// Find all tracks by an artist (across albums), paginated and ordered by
/// album then track number — the music-browsing surface for MAR-018.
/// `restriction` (MAR-034) optionally filters by content rating.
pub async fn find_by_artist_id_paginated(
    pool: &SqlitePool,
    params: &FindByArtistIdPaginated,
    restriction: Option<&ContentRestriction>,
) -> Result<Vec<MediaItem>, ModelError> {
    let mut builder = QueryBuilder::<Sqlite>::new(
        "SELECT mi.id, mi.library_id, mi.path, mi.size, mi.mtime, \
                    mi.missing_since, mi.season_id, mi.episode_number, \
                    mi.album_id, mi.track_number, \
                    mi.created_at, mi.updated_at \
             FROM media_items mi \
             JOIN albums a ON a.id = mi.album_id",
    );
    push_content_rating_join(&mut builder, restriction, "mi.id");
    builder.push(" WHERE a.artist_id = ");
    builder.push_bind(params.artist_id.clone());
    push_content_rating_filter(&mut builder, restriction);
    builder.push(" ORDER BY a.title, mi.track_number LIMIT ");
    builder.push_bind(params.limit);
    builder.push(" OFFSET ");
    builder.push_bind(params.offset);

    builder
        .build_query_as::<MediaItem>()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Count all tracks by an artist (across albums).
/// `restriction` (MAR-034) optionally filters by content rating.
pub async fn count_by_artist_id(
    pool: &SqlitePool,
    artist_id: ArtistId,
    restriction: Option<&ContentRestriction>,
) -> Result<i64, ModelError> {
    let mut builder = QueryBuilder::<Sqlite>::new(
        "SELECT COUNT(*) FROM media_items mi \
         JOIN albums a ON a.id = mi.album_id",
    );
    push_content_rating_join(&mut builder, restriction, "mi.id");
    builder.push(" WHERE a.artist_id = ");
    builder.push_bind(artist_id);
    push_content_rating_filter(&mut builder, restriction);

    let row: (i64,) = builder
        .build_query_as()
        .fetch_one(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.0)
}

/// Load media items by their ids, preserving no particular order.
///
/// Returns an empty `Vec` when `ids` is empty — no query is executed. Used by
/// the favorites listing to batch-load items after ordering the id list by
/// favorite recency.
pub async fn find_by_ids(pool: &SqlitePool, ids: &[ItemId]) -> Result<Vec<MediaItem>, ModelError> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }

    let mut builder = QueryBuilder::new(
        "SELECT id, library_id, path, size, mtime, missing_since, season_id, \
                    episode_number, album_id, track_number, created_at, updated_at \
             FROM media_items WHERE id IN (",
    );
    let mut separated = builder.separated(", ");
    for id in ids {
        separated.push_bind(id.clone());
    }
    separated.push_unseparated(")");

    builder
        .build_query_as::<MediaItem>()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

// ---------------------------------------------------------------------------
// Batch operations — used by the scanner for bulk inserts/updates. Each
// function manages its own transaction so callers don't need to pass one.
//
// Wrapping thousands of individual INSERTs in a single transaction avoids
// per-row fsync overhead (the dominant cold-start bottleneck).
// ---------------------------------------------------------------------------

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
            "INSERT OR IGNORE INTO media_items \
                 (id, library_id, path, size, mtime, created_at, updated_at, \
                  season_id, episode_number, album_id, track_number) ",
        );

        qb.push_values(chunk, |mut b, item| {
            b.push_bind(ItemId::new())
                .push_bind(item.library_id())
                .push_bind(item.path())
                .push_bind(item.size())
                .push_bind(item.mtime())
                .push_bind(item.created_at())
                .push_bind(item.updated_at())
                .push_bind(item.season_id())
                .push_bind(item.episode_number())
                .push_bind(item.album_id())
                .push_bind(item.track_number());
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
    updates: &[(ItemId, i64, i64)], // (id, size, mtime)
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
pub async fn clear_missing_batch(pool: &SqlitePool, ids: &[ItemId]) -> Result<(), ModelError> {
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
    ids: &[ItemId],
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
