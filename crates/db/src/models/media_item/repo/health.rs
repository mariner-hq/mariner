//! MediaItem repository — health.

use super::*;

/// Probable duplicate detection (v1): present, probed items grouped by
/// `(size, duration_seconds)` with more than one member. Unprobed items have
/// no duration and are excluded — the UI copy says so honestly. Capped at
/// `max_groups` groups / `max_items_per_group` members.
pub async fn find_duplicate_groups(
    pool: &SqlitePool,
    max_groups: i64,
    max_items_per_group: i64,
) -> Result<Vec<(DuplicateGroup, Vec<DuplicateItem>)>, ModelError> {
    // Every group's members in ONE query (no per-group round trips): the
    // window function caps each group at `max_items_per_group` in SQL so the
    // fetch stays bounded even when a group has hundreds of members. Group
    // order is item_count DESC, size DESC; members are ordered by library
    // then path inside each group.
    #[derive(Debug, sqlx::FromRow)]
    struct RankedDuplicateItem {
        id: ItemId,
        title: Option<String>,
        path: String,
        library_name: String,
        size: i64,
        duration_seconds: f64,
        item_count: i64,
    }
    let rows: Vec<RankedDuplicateItem> = sqlx::query_as::<_, RankedDuplicateItem>(
        "WITH dups(size, duration_seconds, item_count) AS (\
            SELECT mi.size, ti.duration_seconds, COUNT(*) \
            FROM media_items mi \
            JOIN media_technical_info ti ON ti.media_item_id = mi.id \
            WHERE mi.missing_since IS NULL AND ti.duration_seconds IS NOT NULL \
            GROUP BY mi.size, ti.duration_seconds \
            HAVING COUNT(*) > 1 \
            ORDER BY COUNT(*) DESC, mi.size DESC \
            LIMIT ?1 \
         ), ranked AS (\
            SELECT mi.id AS id, mm.title AS title, mi.path AS path, \
                   l.name AS library_name, mi.size AS size, \
                   ti.duration_seconds AS duration_seconds, d.item_count, \
                   ROW_NUMBER() OVER (\
                     PARTITION BY mi.size, ti.duration_seconds \
                     ORDER BY l.name, mi.path \
                   ) AS rn \
            FROM media_items mi \
            JOIN media_technical_info ti ON ti.media_item_id = mi.id \
            LEFT JOIN media_metadata mm ON mm.media_item_id = mi.id \
            JOIN libraries l ON l.id = mi.library_id \
            JOIN dups d ON d.size = mi.size AND d.duration_seconds = ti.duration_seconds \
            WHERE mi.missing_since IS NULL \
         ) \
         SELECT id, title, path, library_name, size, duration_seconds, item_count \
         FROM ranked WHERE rn <= ?2 \
         ORDER BY item_count DESC, size DESC, duration_seconds DESC, library_name, path",
    )
    .bind(max_groups)
    .bind(max_items_per_group)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    if rows.is_empty() {
        return Ok(Vec::new());
    }

    // Re-group the flat rows by (size, duration) — the ORDER BY keeps each
    // group contiguous. `item_count` on the first row of each group is the
    // group's true size (from the dups CTE), not the capped fetch.
    let mut result: Vec<(DuplicateGroup, Vec<DuplicateItem>)> = Vec::new();
    let mut current_key: Option<(i64, f64)> = None;
    let mut current_count = 0i64;
    let mut current_items: Vec<DuplicateItem> = Vec::new();
    for row in rows {
        let key = (row.size, row.duration_seconds);
        if current_key != Some(key) {
            if let Some((size, duration_seconds)) = current_key {
                result.push((
                    DuplicateGroup {
                        size,
                        duration_seconds,
                        item_count: current_count,
                    },
                    std::mem::take(&mut current_items),
                ));
            }
            current_key = Some(key);
            current_count = row.item_count;
        }
        current_items.push(DuplicateItem {
            id: row.id,
            title: row.title,
            path: row.path,
            library_name: row.library_name,
            size: row.size,
        });
    }
    if let Some((size, duration_seconds)) = current_key {
        result.push((
            DuplicateGroup {
                size,
                duration_seconds,
                item_count: current_count,
            },
            current_items,
        ));
    }
    Ok(result)
}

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

/// Find all media items (episodes) belonging to a season, ordered by episode number.
///
/// Loads every row for the given season without pagination — fine for repository
/// callers but a production TV-browsing endpoint should use a paginated variant
/// (to be added when TV endpoints are built).
// Used by this crate's tests only.
/// A group of duplicate media items: same probed duration and same file size.
#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
pub struct DuplicateGroup {
    pub size: i64,
    pub duration_seconds: f64,
    pub item_count: i64,
}

/// One member of a duplicate group.
#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
pub struct DuplicateItem {
    pub id: ItemId,
    pub title: Option<String>,
    pub path: String,
    pub library_name: String,
    pub size: i64,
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
