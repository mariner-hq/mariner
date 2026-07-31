use crate::models::error::ModelError;
use crate::models::tv_season;
use sqlx::QueryBuilder;
use sqlx::SqlitePool;

/// An individual media file discovered during a scan.
/// Links to a library via `library_id`.
///
/// For TV episodes, `season_id` and `episode_number` are populated (MAR-017).
/// Movies and music items keep both `NULL` — the schema enforces this with a
/// partial unique index on `(season_id, episode_number)`.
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
    /// `NULL` for movies/music; the TV season this episode belongs to (MAR-017).
    pub season_id: Option<i64>,
    /// `NULL` for movies/music; the episode number within its season (MAR-017).
    pub episode_number: Option<i64>,
    /// `NULL` for movies/TV; the album this track belongs to (MAR-018).
    pub album_id: Option<i64>,
    /// `NULL` for movies/TV; the track number within its album (MAR-018).
    pub track_number: Option<i64>,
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
    pub season_id: Option<i64>,
    pub episode_number: Option<i64>,
    pub album_id: Option<i64>,
    pub track_number: Option<i64>,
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
    pub season_id: Option<i64>,
    pub episode_number: Option<i64>,
    pub album_id: Option<i64>,
    pub track_number: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
    pub library_name: String,
    pub library_type: String,
}

/// Insert a new media item and return the full row with its generated id.
pub async fn insert(pool: &SqlitePool, new: &NewMediaItem) -> Result<MediaItem, ModelError> {
    sqlx::query_as::<_, MediaItem>(
        "INSERT INTO media_items (library_id, path, size, mtime, created_at, updated_at, \
                               season_id, episode_number, album_id, track_number) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10) \
         RETURNING id, library_id, path, size, mtime, missing_since, season_id, \
                   episode_number, album_id, track_number, created_at, updated_at",
    )
    .bind(new.library_id)
    .bind(&new.path)
    .bind(new.size)
    .bind(new.mtime)
    .bind(new.created_at)
    .bind(new.updated_at)
    .bind(new.season_id)
    .bind(new.episode_number)
    .bind(new.album_id)
    .bind(new.track_number)
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find a media item by its id.
pub async fn find_by_id(pool: &SqlitePool, id: i64) -> Result<MediaItem, ModelError> {
    sqlx::query_as::<_, MediaItem>(
        "SELECT id, library_id, path, size, mtime, missing_since, season_id, \
                episode_number, album_id, track_number, created_at, updated_at \
         FROM media_items WHERE id = ?1",
    )
    .bind(id)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?
    .ok_or_else(|| ModelError::MediaItemNotFound(id.to_string()))
}

/// Parameters for finding a media item by path and library.
#[derive(Debug, Clone)]
pub struct FindByPathAndLibrary {
    pub path: String,
    pub library_id: i64,
}

/// Find a media item by its path and library id (used after insert to retrieve the row).
pub async fn find_by_path_and_library(
    pool: &SqlitePool,
    params: &FindByPathAndLibrary,
) -> Result<MediaItem, ModelError> {
    sqlx::query_as::<_, MediaItem>(
        "SELECT id, library_id, path, size, mtime, missing_since, season_id, \
                episode_number, album_id, track_number, created_at, updated_at \
         FROM media_items WHERE path = ?1 AND library_id = ?2",
    )
    .bind(&params.path)
    .bind(params.library_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?
    .ok_or_else(|| {
        ModelError::MediaItemNotFound(format!("{} in library {}", params.path, params.library_id))
    })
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
        "SELECT id, library_id, path, size, mtime, missing_since, season_id, \
                episode_number, album_id, track_number, created_at, updated_at \
         FROM media_items WHERE library_id = ?1 ORDER BY path",
    )
    .bind(library_id)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Parameters for paginated media item queries.
#[derive(Debug, Clone)]
pub struct FindPaginated {
    pub library_id: i64,
    pub offset: i64,
    pub limit: i64,
}

/// Find media items in a library with offset/limit pagination, ordered by path.
pub async fn find_by_library_id_paginated(
    pool: &SqlitePool,
    params: &FindPaginated,
) -> Result<Vec<MediaItem>, ModelError> {
    sqlx::query_as::<_, MediaItem>(
        "SELECT id, library_id, path, size, mtime, missing_since, season_id, \
                episode_number, album_id, track_number, created_at, updated_at \
         FROM media_items WHERE library_id = ?1 ORDER BY path LIMIT ?2 OFFSET ?3",
    )
    .bind(params.library_id)
    .bind(params.limit)
    .bind(params.offset)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Parameters for finding media items tagged with a given genre, paginated.
#[derive(Debug, Clone)]
pub struct FindByGenrePaginated {
    pub genre_id: i64,
    pub offset: i64,
    pub limit: i64,
}

/// Find media items tagged with a given genre, with offset/limit pagination.
///
/// Joins `media_items` with `media_item_genres` and returns full `MediaItem`
/// structs ordered by path. This avoids an N+1 ID→item fetch when building
/// API responses.
pub async fn find_by_genre_id_paginated(
    pool: &SqlitePool,
    params: &FindByGenrePaginated,
) -> Result<Vec<MediaItem>, ModelError> {
    sqlx::query_as::<_, MediaItem>(
        "SELECT mi.id, mi.library_id, mi.path, mi.size, mi.mtime, \
                mi.missing_since, mi.season_id, mi.episode_number, \
                mi.album_id, mi.track_number, mi.created_at, mi.updated_at \
         FROM media_items mi \
         JOIN media_item_genres mig ON mig.media_item_id = mi.id \
         WHERE mig.genre_id = ?1 \
         ORDER BY mi.path LIMIT ?2 OFFSET ?3",
    )
    .bind(params.genre_id)
    .bind(params.limit)
    .bind(params.offset)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Parameters for finding media items a person is credited in, paginated.
#[derive(Debug, Clone)]
pub struct FindByPersonPaginated {
    pub person_id: i64,
    pub offset: i64,
    pub limit: i64,
}

/// Find distinct media items a person is credited in (cast or crew), paginated.
///
/// Uses UNION to collect media_item_ids from both cast and crew tables,
/// then joins to media_items to return full rows ordered by path.
pub async fn find_by_person_id_paginated(
    pool: &SqlitePool,
    params: &FindByPersonPaginated,
) -> Result<Vec<MediaItem>, ModelError> {
    sqlx::query_as::<_, MediaItem>(
        "SELECT mi.id, mi.library_id, mi.path, mi.size, mi.mtime, \
                mi.missing_since, mi.season_id, mi.episode_number, \
                mi.album_id, mi.track_number, mi.created_at, mi.updated_at \
         FROM media_items mi \
         WHERE mi.id IN ( \
             SELECT media_item_id FROM media_item_cast WHERE person_id = ?1 \
             UNION \
             SELECT media_item_id FROM media_item_crew WHERE person_id = ?1 \
         ) \
         ORDER BY mi.path LIMIT ?2 OFFSET ?3",
    )
    .bind(params.person_id)
    .bind(params.limit)
    .bind(params.offset)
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

/// Parameters for title-based search.
#[derive(Debug, Clone)]
pub struct SearchByTitle<'a> {
    pub query: &'a str,
    pub media_type: Option<&'a str>,
    pub offset: i64,
    pub limit: i64,
}

/// Search media items by title substring, optionally filtered by library type.
///
/// Joins through `media_metadata` and `libraries` to match against the
/// effective metadata title (not the raw filename). Uses simple
/// `LIKE '%query%'` matching — not FTS5 (deferred to a future task).
pub async fn search_by_title(
    pool: &SqlitePool,
    params: &SearchByTitle<'_>,
) -> Result<Vec<MediaItem>, ModelError> {
    sqlx::query_as::<_, MediaItem>(
        "SELECT mi.id, mi.library_id, mi.path, mi.size, mi.mtime, \
                mi.missing_since, mi.season_id, mi.episode_number, \
                mi.album_id, mi.track_number, \
                mi.created_at, mi.updated_at \
         FROM media_items mi \
         JOIN media_metadata mm ON mm.media_item_id = mi.id \
         JOIN libraries l ON l.id = mi.library_id \
         WHERE mm.title LIKE '%' || ?1 || '%' \
           AND (?2 IS NULL OR l.type = ?2) \
         ORDER BY mm.title \
         LIMIT ?3 OFFSET ?4",
    )
    .bind(params.query)
    .bind(params.media_type)
    .bind(params.limit)
    .bind(params.offset)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Parameters for counting search results by title.
#[derive(Debug, Clone)]
pub struct CountSearchByTitle<'a> {
    pub query: &'a str,
    pub media_type: Option<&'a str>,
}

/// Count media items matching a title search, optionally filtered by library type.
pub async fn count_search_by_title(
    pool: &SqlitePool,
    params: &CountSearchByTitle<'_>,
) -> Result<i64, ModelError> {
    let row: (i64,) = sqlx::query_as(
        "SELECT COUNT(*) \
         FROM media_items mi \
         JOIN media_metadata mm ON mm.media_item_id = mi.id \
         JOIN libraries l ON l.id = mi.library_id \
         WHERE mm.title LIKE '%' || ?1 || '%' \
           AND (?2 IS NULL OR l.type = ?2)",
    )
    .bind(params.query)
    .bind(params.media_type)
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
                mi.season_id, mi.episode_number, \
                mi.album_id, mi.track_number, \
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

/// Parameters for updating size and mtime of a media item.
#[derive(Debug, Clone)]
pub struct UpdateSizeMtime {
    pub id: i64,
    pub size: i64,
    pub mtime: i64,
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
            .bind(params.id)
            .execute(pool)
            .await
            .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    if result.rows_affected() == 0 {
        return Err(ModelError::MediaItemNotFound(params.id.to_string()));
    }

    find_by_id(pool, params.id).await
}

/// Parameters for marking a media item as missing.
#[derive(Debug, Clone)]
pub struct MarkMissing {
    pub id: i64,
    pub missing_since: i64,
}

/// Set `missing_since` on a media item. Called by the scanner when a
/// previously-known file is no longer found on disk.
pub async fn mark_missing(
    pool: &SqlitePool,
    params: &MarkMissing,
) -> Result<MediaItem, ModelError> {
    let result =
        sqlx::query("UPDATE media_items SET missing_since = ?1, updated_at = ?2 WHERE id = ?3")
            .bind(params.missing_since)
            .bind(params.missing_since)
            .bind(params.id)
            .execute(pool)
            .await
            .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    if result.rows_affected() == 0 {
        return Err(ModelError::MediaItemNotFound(params.id.to_string()));
    }

    find_by_id(pool, params.id).await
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

/// Parameters for updating a media item's path/size/mtime.
#[derive(Debug, Clone)]
pub struct UpdateMediaItem {
    pub id: i64,
    pub path: String,
    pub size: i64,
    pub mtime: i64,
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
            .bind(params.id)
            .execute(pool)
            .await
            .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    if result.rows_affected() == 0 {
        return Err(ModelError::MediaItemNotFound(params.id.to_string()));
    }

    find_by_id(pool, params.id).await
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

/// Parameters for linking a media item to a TV season (MAR-017).
#[derive(Debug, Clone)]
pub struct LinkToSeasonParams {
    /// The media item to link.
    pub id: i64,
    /// The target season (must reference a valid tv_seasons row).
    pub season_id: i64,
    /// The episode number within the season.
    pub episode_number: i64,
}

/// Link a media item to a TV season and set its episode number (MAR-017).
///
/// Sets both `season_id` and `episode_number` in a single update. Validates
/// that the season exists before performing the write — a nonexistent
/// `season_id` returns `TvSeasonNotFound`. Returns the updated row on
/// success, or `MediaItemNotFound` if no `media_items` row matches.
pub async fn link_to_season(
    pool: &SqlitePool,
    params: &LinkToSeasonParams,
) -> Result<MediaItem, ModelError> {
    // Validate that the season exists before touching media_items.
    // Without this check a bogus season_id would hit the FK constraint
    // and produce an opaque DatabaseError instead of a typed TvSeasonNotFound.
    //
    // NOTE: there is a theoretical TOCTOU window between this SELECT and the
    // UPDATE below -- a concurrent deletion of the season could still trigger
    // the FK constraint. In practice this is irrelevant because seasons are
    // only deleted through admin operations, never during enrichment.
    tv_season::find_by_id(pool, params.season_id).await?;

    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| ModelError::DatabaseError(format!("system clock error: {e}")))?
        .as_secs() as i64;

    let result = sqlx::query(
        "UPDATE media_items SET season_id = ?1, episode_number = ?2, updated_at = ?3 WHERE id = ?4",
    )
    .bind(params.season_id)
    .bind(params.episode_number)
    .bind(now)
    .bind(params.id)
    .execute(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    if result.rows_affected() == 0 {
        return Err(ModelError::MediaItemNotFound(params.id.to_string()));
    }

    find_by_id(pool, params.id).await
}

/// Parameters for linking a media item to an album (MAR-018).
pub struct LinkToAlbumParams {
    /// The media item to link.
    pub id: i64,
    /// The target album (must reference a valid albums row).
    pub album_id: i64,
    /// The track number within the album.
    pub track_number: i64,
}

/// Link a media item to an album and set its track number (MAR-018).
///
/// Sets both `album_id` and `track_number` in a single update. Validates
/// that the album exists before performing the write — a nonexistent
/// `album_id` returns `AlbumNotFound`. Returns the updated row on
/// success, or `MediaItemNotFound` if no `media_items` row matches.
pub async fn link_to_album(
    pool: &SqlitePool,
    params: &LinkToAlbumParams,
) -> Result<MediaItem, ModelError> {
    // Validate that the album exists before touching media_items.
    crate::models::album::find_by_id(pool, params.album_id).await?;

    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| ModelError::DatabaseError(format!("system clock error: {e}")))?
        .as_secs() as i64;

    let result = sqlx::query(
        "UPDATE media_items SET album_id = ?1, track_number = ?2, updated_at = ?3 WHERE id = ?4",
    )
    .bind(params.album_id)
    .bind(params.track_number)
    .bind(now)
    .bind(params.id)
    .execute(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    if result.rows_affected() == 0 {
        return Err(ModelError::MediaItemNotFound(params.id.to_string()));
    }

    find_by_id(pool, params.id).await
}

/// Find all media items (episodes) belonging to a season, ordered by episode number.
///
/// Loads every row for the given season without pagination — fine for repository
/// callers but a production TV-browsing endpoint should use a paginated variant
/// (to be added when TV endpoints are built).
pub async fn find_by_season_id(
    pool: &SqlitePool,
    season_id: i64,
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
    show_id: i64,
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
/// divided by 10 bind-parameters per row, with comfortable headroom.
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
            "INSERT OR IGNORE INTO media_items \
             (library_id, path, size, mtime, created_at, updated_at, \
              season_id, episode_number, album_id, track_number) ",
        );

        qb.push_values(chunk, |mut b, item| {
            b.push_bind(item.library_id)
                .push_bind(&item.path)
                .push_bind(item.size)
                .push_bind(item.mtime)
                .push_bind(item.created_at)
                .push_bind(item.updated_at)
                .push_bind(item.season_id)
                .push_bind(item.episode_number)
                .push_bind(item.album_id)
                .push_bind(item.track_number);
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

/// Parameters for batch-marking media items as missing.
#[derive(Debug, Clone)]
pub struct MarkMissingBatch<'a> {
    pub ids: &'a [i64],
    pub missing_since: i64,
}

/// Bulk-set `missing_since` for many media items (files gone missing).
pub async fn mark_missing_batch(
    pool: &SqlitePool,
    params: MarkMissingBatch<'_>,
) -> Result<(), ModelError> {
    if params.ids.is_empty() {
        return Ok(());
    }

    let mut tx = pool
        .begin()
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    for id in params.ids {
        sqlx::query("UPDATE media_items SET missing_since = ?1, updated_at = ?2 WHERE id = ?3")
            .bind(params.missing_since)
            .bind(params.missing_since)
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
    use crate::models::{
        library, tv_season, tv_show, LibraryType, NewLibrary, NewMediaItem, NewTvSeason, NewTvShow,
    };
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
                season_id: None,
                episode_number: None,
                album_id: None,
                track_number: None,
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
            season_id: None,
            episode_number: None,
            album_id: None,
            track_number: None,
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
                season_id: None,
                episode_number: None,
                album_id: None,
                track_number: None,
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
                season_id: None,
                episode_number: None,
                album_id: None,
                track_number: None,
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
                season_id: None,
                episode_number: None,
                album_id: None,
                track_number: None,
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
                season_id: None,
                episode_number: None,
                album_id: None,
                track_number: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert media item");

        let found = find_by_path_and_library(
            &pool,
            &FindByPathAndLibrary {
                path: "/movies/test.mkv".to_owned(),
                library_id: lib.id,
            },
        )
        .await
        .expect("should find by path and library");

        assert_eq!(found.id, item.id);
        assert_eq!(found.path, "/movies/test.mkv");
        assert_eq!(found.library_id, lib.id);
    }

    #[tokio::test]
    async fn find_by_path_and_library_sad_not_found() {
        let pool = test_support::test_pool().await;

        let err = find_by_path_and_library(
            &pool,
            &FindByPathAndLibrary {
                path: "/nonexistent/path.mkv".to_owned(),
                library_id: 999,
            },
        )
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
                season_id: None,
                episode_number: None,
                album_id: None,
                track_number: None,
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
                season_id: None,
                episode_number: None,
                album_id: None,
                track_number: None,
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
                season_id: None,
                episode_number: None,
                album_id: None,
                track_number: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert media item");

        let new_size = 600_000_000;
        let new_mtime = t + 3600;

        let updated = update(
            &pool,
            &UpdateMediaItem {
                id: item.id,
                path: item.path.clone(),
                size: new_size,
                mtime: new_mtime,
            },
        )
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

        let err = update(
            &pool,
            &UpdateMediaItem {
                id: 99999,
                path: String::new(),
                size: 100,
                mtime: t,
            },
        )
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
                season_id: None,
                episode_number: None,
                album_id: None,
                track_number: None,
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
                season_id: None,
                episode_number: None,
                album_id: None,
                track_number: None,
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
        let results = search_by_title(
            &pool,
            &SearchByTitle {
                query: "incept",
                media_type: None,
                offset: 0,
                limit: 20,
            },
        )
        .await
        .expect("search");
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].id, item.id);

        // No match
        let empty = search_by_title(
            &pool,
            &SearchByTitle {
                query: "zzzznomatch",
                media_type: None,
                offset: 0,
                limit: 20,
            },
        )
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
                season_id: None,
                episode_number: None,
                album_id: None,
                track_number: None,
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
                season_id: None,
                episode_number: None,
                album_id: None,
                track_number: None,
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
        let all = search_by_title(
            &pool,
            &SearchByTitle {
                query: "Shared",
                media_type: None,
                offset: 0,
                limit: 20,
            },
        )
        .await
        .expect("search all");
        assert_eq!(all.len(), 2);

        // With movie filter
        let movies = search_by_title(
            &pool,
            &SearchByTitle {
                query: "Shared",
                media_type: Some("movie"),
                offset: 0,
                limit: 20,
            },
        )
        .await
        .expect("search movies");
        assert_eq!(movies.len(), 1);
        assert_eq!(movies[0].id, movie_item.id);

        // With tv filter
        let tv = search_by_title(
            &pool,
            &SearchByTitle {
                query: "Shared",
                media_type: Some("tv"),
                offset: 0,
                limit: 20,
            },
        )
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
                    season_id: None,
                    episode_number: None,
                    album_id: None,
                    track_number: None,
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
        let page1 = search_by_title(
            &pool,
            &SearchByTitle {
                query: "Page",
                media_type: None,
                offset: 0,
                limit: 2,
            },
        )
        .await
        .expect("search page1");
        assert_eq!(page1.len(), 2);

        // Second page: offset=2, limit=2
        let page2 = search_by_title(
            &pool,
            &SearchByTitle {
                query: "Page",
                media_type: None,
                offset: 2,
                limit: 2,
            },
        )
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
                    season_id: None,
                    episode_number: None,
                    album_id: None,
                    track_number: None,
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

        let count = count_search_by_title(
            &pool,
            &CountSearchByTitle {
                query: "Count",
                media_type: None,
            },
        )
        .await
        .expect("count");
        assert_eq!(count, 2);

        let count_no_match = count_search_by_title(
            &pool,
            &CountSearchByTitle {
                query: "Nonexistent",
                media_type: None,
            },
        )
        .await
        .expect("count no match");
        assert_eq!(count_no_match, 0);
    }

    // ------------------------------------------------------------------
    // TV episode linking (MAR-017)
    // ------------------------------------------------------------------

    /// Pre-seeded TV hierarchy -- holds a library, show, and season ready for use.
    struct TvTestContext {
        library_id: i64,
        show_id: i64,
        season_id: i64,
        t: i64,
    }

    /// Pre-seeded TV hierarchy -- holds a library, show, and season ready for use.
    async fn seed_tv_hierarchy(pool: &SqlitePool) -> TvTestContext {
        let t = test_support::now_secs();
        let lib = library::insert(
            pool,
            &NewLibrary {
                name: "TV Tests".to_owned(),
                r#type: LibraryType::Tv,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("seed library");

        let show = tv_show::insert(
            pool,
            &NewTvShow {
                library_id: lib.id,
                title: "Test Show".to_owned(),
                provider_id: None,
                provider: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("seed show");

        let season = tv_season::insert(
            pool,
            &NewTvSeason {
                show_id: show.id,
                season_number: 1,
                provider_id: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("seed season");

        TvTestContext {
            library_id: lib.id,
            show_id: show.id,
            season_id: season.id,
            t,
        }
    }

    #[tokio::test]
    async fn link_to_season_sets_season_id_and_episode_number() {
        let pool = test_support::test_pool().await;
        let ctx = seed_tv_hierarchy(&pool).await;

        let item = insert(
            &pool,
            &NewMediaItem {
                library_id: ctx.library_id,
                path: "/tv/test_show/s01e03.mkv".to_owned(),
                size: 500_000_000,
                mtime: ctx.t,
                season_id: None,
                episode_number: None,
                album_id: None,
                track_number: None,
                created_at: ctx.t,
                updated_at: ctx.t,
            },
        )
        .await
        .expect("insert media item");

        // Before linking, both fields are NULL.
        assert!(item.season_id.is_none());
        assert!(item.episode_number.is_none());

        // Link to the season.
        let linked = link_to_season(
            &pool,
            &LinkToSeasonParams {
                id: item.id,
                season_id: ctx.season_id,
                episode_number: 3,
            },
        )
        .await
        .expect("link_to_season");

        assert_eq!(linked.id, item.id);
        assert_eq!(linked.season_id, Some(ctx.season_id));
        assert_eq!(linked.episode_number, Some(3));
        // Other fields are unchanged.
        assert_eq!(linked.path, "/tv/test_show/s01e03.mkv");
        assert_eq!(linked.size, 500_000_000);
    }

    #[tokio::test]
    async fn link_to_season_nonexistent_item_returns_not_found() {
        let pool = test_support::test_pool().await;
        let ctx = seed_tv_hierarchy(&pool).await;

        let err = link_to_season(
            &pool,
            &LinkToSeasonParams {
                id: 99999,
                season_id: ctx.season_id,
                episode_number: 1,
            },
        )
        .await
        .expect_err("should fail");
        assert!(
            matches!(&err, ModelError::MediaItemNotFound(id) if id == "99999"),
            "expected MediaItemNotFound, got: {err}"
        );
    }

    #[tokio::test]
    async fn duplicate_season_episode_is_rejected() {
        let pool = test_support::test_pool().await;
        let ctx = seed_tv_hierarchy(&pool).await;

        // Insert two episode files.
        let episode_a = insert(
            &pool,
            &NewMediaItem {
                library_id: ctx.library_id,
                path: "/tv/test_show/s01e05.mkv".to_owned(),
                size: 500_000_000,
                mtime: ctx.t,
                season_id: Some(ctx.season_id),
                episode_number: Some(5),
                album_id: None,
                track_number: None,
                created_at: ctx.t,
                updated_at: ctx.t,
            },
        )
        .await
        .expect("insert episode A");

        // Attempt to link episode B to the same (season_id, episode_number).
        // Should fail with a UNIQUE constraint violation on the partial index.
        let episode_b = insert(
            &pool,
            &NewMediaItem {
                library_id: ctx.library_id,
                path: "/tv/test_show/s01e05_alt.mkv".to_owned(),
                size: 600_000_000,
                mtime: ctx.t,
                season_id: None,
                episode_number: None,
                album_id: None,
                track_number: None,
                created_at: ctx.t,
                updated_at: ctx.t,
            },
        )
        .await
        .expect("insert episode B");

        // Use link_to_season (same as what the enrichment pipeline will use).
        let err = link_to_season(
            &pool,
            &LinkToSeasonParams {
                id: episode_b.id,
                season_id: ctx.season_id,
                episode_number: 5,
            },
        )
        .await
        .expect_err("duplicate season+episode should be rejected");

        let msg = err.to_string().to_lowercase();
        assert!(
            msg.contains("unique") || msg.contains("constraint"),
            "expected UNIQUE constraint violation, got: {err}"
        );

        // Episode A is still intact.
        let found = find_by_id(&pool, episode_a.id).await.expect("episode A");
        assert_eq!(found.season_id, Some(ctx.season_id));
        assert_eq!(found.episode_number, Some(5));
    }

    #[tokio::test]
    async fn movie_round_trips_with_null_season_id() {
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
        .expect("insert movie library");

        let item = insert(
            &pool,
            &NewMediaItem {
                library_id: lib.id,
                path: "/movies/example_title.mkv".to_owned(),
                size: 2_000_000_000,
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
        .expect("insert movie");

        // After insert, season fields are NULL.
        assert!(item.season_id.is_none(), "movie should have no season_id");
        assert!(
            item.episode_number.is_none(),
            "movie should have no episode_number"
        );

        // Round-trip through find_by_id.
        let found = find_by_id(&pool, item.id).await.expect("find_by_id");
        assert!(found.season_id.is_none());
        assert!(found.episode_number.is_none());

        // Round-trip through find_with_library_by_id.
        let joined = find_with_library_by_id(&pool, item.id)
            .await
            .expect("find_with_library_by_id");
        assert!(joined.season_id.is_none());
        assert!(joined.episode_number.is_none());
        assert_eq!(joined.library_name, "Movies");
        assert_eq!(joined.library_type, "movie");
    }

    #[tokio::test]
    async fn find_by_season_id_returns_episodes_ordered() {
        let pool = test_support::test_pool().await;
        let ctx = seed_tv_hierarchy(&pool).await;

        // Insert episode 2 first, then episode 1.
        let _e2 = insert(
            &pool,
            &NewMediaItem {
                library_id: ctx.library_id,
                path: "/tv/test_show/s01e02.mkv".to_owned(),
                size: 500_000_000,
                mtime: ctx.t,
                season_id: Some(ctx.season_id),
                episode_number: Some(2),
                album_id: None,
                track_number: None,
                created_at: ctx.t,
                updated_at: ctx.t,
            },
        )
        .await
        .expect("insert episode 2");

        let _e1 = insert(
            &pool,
            &NewMediaItem {
                library_id: ctx.library_id,
                path: "/tv/test_show/s01e01.mkv".to_owned(),
                size: 500_000_000,
                mtime: ctx.t,
                season_id: Some(ctx.season_id),
                episode_number: Some(1),
                album_id: None,
                track_number: None,
                created_at: ctx.t,
                updated_at: ctx.t,
            },
        )
        .await
        .expect("insert episode 1");

        let episodes = find_by_season_id(&pool, ctx.season_id)
            .await
            .expect("find_by_season_id");
        assert_eq!(episodes.len(), 2);
        assert_eq!(episodes[0].episode_number, Some(1));
        assert_eq!(episodes[1].episode_number, Some(2));
    }

    #[tokio::test]
    async fn find_by_show_id_returns_episodes_across_seasons() {
        let pool = test_support::test_pool().await;
        let ctx = seed_tv_hierarchy(&pool).await;

        // Create a second season under the same show.
        let season2 = tv_season::insert(
            &pool,
            &NewTvSeason {
                show_id: ctx.show_id,
                season_number: 2,
                provider_id: None,
                created_at: ctx.t,
                updated_at: ctx.t,
            },
        )
        .await
        .expect("insert season 2");

        // Link episode 5 to season 1.
        let _e_s1e5 = insert(
            &pool,
            &NewMediaItem {
                library_id: ctx.library_id,
                path: "/tv/test_show/s01e05.mkv".to_owned(),
                size: 500_000_000,
                mtime: ctx.t,
                season_id: Some(ctx.season_id),
                episode_number: Some(5),
                album_id: None,
                track_number: None,
                created_at: ctx.t,
                updated_at: ctx.t,
            },
        )
        .await
        .expect("insert s01e05");

        // Link episode 1 to season 2.
        let _e_s2e1 = insert(
            &pool,
            &NewMediaItem {
                library_id: ctx.library_id,
                path: "/tv/test_show/s02e01.mkv".to_owned(),
                size: 500_000_000,
                mtime: ctx.t,
                season_id: Some(season2.id),
                episode_number: Some(1),
                album_id: None,
                track_number: None,
                created_at: ctx.t,
                updated_at: ctx.t,
            },
        )
        .await
        .expect("insert s02e01");

        let episodes = find_by_show_id(&pool, ctx.show_id)
            .await
            .expect("find_by_show_id");

        // Ordered by season_number, then episode_number: s01e05, then s02e01.
        assert_eq!(episodes.len(), 2);
        assert_eq!(episodes[0].season_id, Some(ctx.season_id));
        assert_eq!(episodes[0].episode_number, Some(5));
        assert_eq!(episodes[1].season_id, Some(season2.id));
        assert_eq!(episodes[1].episode_number, Some(1));
    }

    // ── MAR-018: album / track_number ──────────────────────────────────

    #[tokio::test]
    async fn link_to_album_nonexistent_album_returns_album_not_found() {
        let pool = test_support::test_pool().await;

        let err = link_to_album(
            &pool,
            &LinkToAlbumParams {
                id: 1,
                album_id: 9999,
                track_number: 1,
            },
        )
        .await
        .expect_err("should fail");

        assert!(
            matches!(&err, ModelError::AlbumNotFound(id) if id == "9999"),
            "expected AlbumNotFound(\"9999\"), got: {err}"
        );
    }

    #[tokio::test]
    async fn insert_media_item_with_album_id_and_track_number_round_trips() {
        let pool = test_support::test_pool().await;
        let t = test_support::now_secs();

        // Seed an artist and album.
        let artist = crate::models::artist::insert(
            &pool,
            &crate::models::NewArtist {
                name: "Daft Punk".to_owned(),
                provider_id: None,
                provider: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert artist");

        let album = crate::models::album::insert(
            &pool,
            &crate::models::NewAlbum {
                artist_id: artist.id,
                title: "Discovery".to_owned(),
                year: Some(2001),
                provider_id: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert album");

        // Seed a music library.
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

        // Insert an item linked to the album.
        let item = insert(
            &pool,
            &NewMediaItem {
                library_id: lib.id,
                path: "/music/daft_punk/discovery/01_one_more_time.flac".to_owned(),
                size: 50_000_000,
                mtime: t,
                season_id: None,
                episode_number: None,
                album_id: Some(album.id),
                track_number: Some(1),
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert media item");

        assert_eq!(item.album_id, Some(album.id));
        assert_eq!(item.track_number, Some(1));

        // Round-trip through find_by_id.
        let found = find_by_id(&pool, item.id).await.expect("find_by_id");
        assert_eq!(found.album_id, Some(album.id));
        assert_eq!(found.track_number, Some(1));

        // A movie item in a different library should still have NULL album fields.
        let movie_lib = library::insert(
            &pool,
            &NewLibrary {
                name: "Movies".to_owned(),
                r#type: LibraryType::Movie,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert movie library");

        let movie_item = insert(
            &pool,
            &NewMediaItem {
                library_id: movie_lib.id,
                path: "/movies/example_title.mkv".to_owned(),
                size: 2_000_000_000,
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
        .expect("insert movie item");

        assert_eq!(movie_item.album_id, None);
        assert_eq!(movie_item.track_number, None);
    }
}
