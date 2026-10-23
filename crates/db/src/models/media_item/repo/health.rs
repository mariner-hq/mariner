//! MediaItem repository — health.

use super::*;

/// Present items whose file disappeared from disk (`missing_since` set).
pub async fn find_missing(pool: &SqlitePool, limit: i64) -> Result<Vec<HealthItem>, ModelError> {
    sqlx::query_as::<_, HealthItem>(
        "SELECT mi.id AS id, mm.title AS title, mi.path AS path, \
             CASE WHEN mi.album_id IS NOT NULL THEN 1 ELSE 0 END AS is_track \
         FROM media_items mi \
         LEFT JOIN media_metadata mm ON mm.media_item_id = mi.id \
         WHERE mi.missing_since IS NOT NULL \
         ORDER BY mi.updated_at DESC LIMIT ?1",
    )
    .bind(limit)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Non-episode items whose provider metadata was flagged `needs_review`. TV
/// episodes are excluded — they roll up into their show (see
/// [`crate::models::tv_show::find_needs_review_shows`]).
pub async fn find_needs_review(
    pool: &SqlitePool,
    limit: i64,
) -> Result<Vec<HealthItem>, ModelError> {
    sqlx::query_as::<_, HealthItem>(
        "SELECT mi.id AS id, mm.title AS title, mi.path AS path, \
             CASE WHEN mi.album_id IS NOT NULL THEN 1 ELSE 0 END AS is_track \
         FROM media_metadata mm \
         JOIN media_items mi ON mi.id = mm.media_item_id \
         WHERE mm.needs_review = 1 AND mi.season_id IS NULL \
         ORDER BY mm.updated_at DESC LIMIT ?1",
    )
    .bind(limit)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Non-episode items currently stuck with a filename-title fallback row
/// (`provider = 'fallback'`) — enrichment failed and they were given a bare
/// title until a later successful enrich replaces it. The admin health page
/// surfaces these so an admin can manually re-match them. TV episodes are
/// excluded — they roll up into their show (see
/// [`crate::models::tv_show::find_fallback_shows`]).
pub async fn find_fallback_metadata(
    pool: &SqlitePool,
    limit: i64,
) -> Result<Vec<HealthItem>, ModelError> {
    sqlx::query_as::<_, HealthItem>(
        "SELECT mi.id AS id, mm.title AS title, mi.path AS path, \
             CASE WHEN mi.album_id IS NOT NULL THEN 1 ELSE 0 END AS is_track \
         FROM media_metadata mm \
         JOIN media_items mi ON mi.id = mm.media_item_id \
         WHERE mm.provider = 'fallback' AND mi.season_id IS NULL AND mm.needs_review = 0 \
         ORDER BY mm.updated_at DESC LIMIT ?1",
    )
    .bind(limit)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Count present media items in movie-type libraries (the overview's "Movies"
/// tile). Movies are defined by their library type, not by row shape — music
/// items also have `season_id`/`album_id` NULL, so a shape-based query would
/// miscount them.
pub async fn count_movies(pool: &SqlitePool) -> Result<i64, ModelError> {
    let row: (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM media_items mi \
         JOIN libraries l ON l.id = mi.library_id \
         WHERE l.type = 'movie' AND mi.missing_since IS NULL",
    )
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.0)
}

/// Count present non-episode media items with **no** provider-metadata row —
/// the overview's "Missing metadata" tile and the health page's media-items
/// bucket. Unenriched items (the post-scan state) count as missing metadata.
/// TV episodes are excluded — they roll up into their show (see
/// [`crate::models::tv_show::count_missing_metadata`]).
pub async fn count_missing_metadata(pool: &SqlitePool) -> Result<i64, ModelError> {
    let row: (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM media_items mi \
         LEFT JOIN media_metadata mm ON mm.media_item_id = mi.id \
         WHERE mi.missing_since IS NULL AND mm.id IS NULL AND mi.season_id IS NULL",
    )
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.0)
}

/// Present non-episode items with no provider-metadata row, newest first — the
/// health page's media-items bucket (capped like the other buckets). TV
/// episodes are excluded — they roll up into their show.
pub async fn find_missing_metadata(
    pool: &SqlitePool,
    limit: i64,
) -> Result<Vec<HealthItem>, ModelError> {
    sqlx::query_as::<_, HealthItem>(
        "SELECT mi.id AS id, NULL AS title, mi.path AS path, \
             CASE WHEN mi.album_id IS NOT NULL THEN 1 ELSE 0 END AS is_track \
         FROM media_items mi \
         LEFT JOIN media_metadata mm ON mm.media_item_id = mi.id \
         WHERE mi.missing_since IS NULL AND mm.id IS NULL AND mi.season_id IS NULL \
         ORDER BY mi.updated_at DESC LIMIT ?1",
    )
    .bind(limit)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Count present items in MOVIE-type libraries that still need a metadata
/// match — the unified needs-review union: flagged `needs_review`, stuck on a
/// filename-title fallback row, or never enriched (no metadata row at all).
/// Scoped by library type so TV-library standalone files (extras, unparseable)
/// never leak into the movie count — they roll up into their parent show.
pub async fn count_needs_review_movies(pool: &SqlitePool) -> Result<i64, ModelError> {
    let row: (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM media_items mi \
         JOIN libraries l ON l.id = mi.library_id \
         LEFT JOIN media_metadata mm ON mm.media_item_id = mi.id \
         WHERE l.type = 'movie' AND mi.missing_since IS NULL \
           AND (mm.id IS NULL OR mm.provider = 'fallback' OR mm.needs_review = 1)",
    )
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.0)
}

/// Present items in MOVIE-type libraries that still need a metadata match —
/// the unified needs-review list (see [`count_needs_review_movies`]).
/// Paginated; each row carries its bucket reason. Ordered newest first.
pub async fn find_needs_review_movies(
    pool: &SqlitePool,
    limit: i64,
    offset: i64,
) -> Result<Vec<HealthItem>, ModelError> {
    sqlx::query_as::<_, HealthItem>(
        "SELECT mi.id AS id, mm.title AS title, mi.path AS path, \
             CASE WHEN mi.album_id IS NOT NULL THEN 1 ELSE 0 END AS is_track, \
             CASE WHEN mm.needs_review = 1 THEN 'needs_review' \
                  WHEN mm.provider = 'fallback' THEN 'fallback' \
                  ELSE 'missing' END AS reason \
         FROM media_items mi \
         JOIN libraries l ON l.id = mi.library_id \
         LEFT JOIN media_metadata mm ON mm.media_item_id = mi.id \
         WHERE l.type = 'movie' AND mi.missing_since IS NULL \
           AND (mm.id IS NULL OR mm.provider = 'fallback' OR mm.needs_review = 1) \
         ORDER BY mi.updated_at DESC LIMIT ?1 OFFSET ?2",
    )
    .bind(limit)
    .bind(offset)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Standalone items (no season) in TV-type libraries still needing a metadata
/// match — the extras roll-up source. These are unparseable TV-library files
/// (DVD extras, one-offs) that must never render as individual needs-review
/// rows; the service attributes them to their parent show folder (path prefix)
/// and surfaces them as badges / an aggregated info line instead.
pub async fn find_tv_library_standalone_issues(
    pool: &SqlitePool,
) -> Result<Vec<HealthItem>, ModelError> {
    sqlx::query_as::<_, HealthItem>(
        "SELECT mi.id AS id, mm.title AS title, mi.path AS path, \
             CASE WHEN mi.album_id IS NOT NULL THEN 1 ELSE 0 END AS is_track, \
             CASE WHEN mm.needs_review = 1 THEN 'needs_review' \
                  WHEN mm.provider = 'fallback' THEN 'fallback' \
                  ELSE 'missing' END AS reason \
         FROM media_items mi \
         JOIN libraries l ON l.id = mi.library_id \
         LEFT JOIN media_metadata mm ON mm.media_item_id = mi.id \
         WHERE l.type = 'tv' AND mi.season_id IS NULL AND mi.missing_since IS NULL \
           AND (mm.id IS NULL OR mm.provider = 'fallback' OR mm.needs_review = 1) \
         ORDER BY mi.updated_at DESC",
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// A health-check row: an item needing attention.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct HealthItem {
    pub id: ItemId,
    pub title: Option<String>,
    pub path: String,
    /// Whether the row is a music track (has an album) vs a movie — lets the
    /// manual-resolve dialog pick the right default provider for it.
    pub is_track: bool,
    /// Why the item is in its bucket — `needs_review` | `fallback` | `missing`.
    /// Populated by the needs-review (unified) queries only; other queries
    /// leave it at its default (`None`).
    #[sqlx(default)]
    pub reason: Option<String>,
}
