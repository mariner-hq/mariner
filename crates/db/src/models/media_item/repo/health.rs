use super::*;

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

/// Non-episode items whose provider metadata is flagged `needs_review`; episodes
/// roll up into their show instead.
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

/// Non-episode items stuck on a filename-title fallback row (`provider =
/// 'fallback'`) — enrichment failed and a later enrich has not replaced it. Episodes
/// roll up into their show instead.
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

/// Present items in movie-type libraries (the overview's "Movies" tile). Defined
/// by library type, not row shape — music items also have NULL season/album.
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

/// Count present non-episode items with **no** provider-metadata row (unenriched
/// items count as missing); episodes roll up into their show.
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

/// Present non-episode items with no metadata row, newest first (the health
/// page's media-items bucket); episodes roll up into their show.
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

/// Count present items in MOVIE-type libraries that still need a metadata match —
/// flagged `needs_review`, stuck on a fallback row, or never enriched. Scoped by
/// library type so TV-library standalone files never leak into the movie count.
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

/// Present items in MOVIE-type libraries that still need a metadata match, with
/// their bucket reason; paginated, newest first.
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

/// Standalone items (no season) in TV-type libraries that still need a metadata
/// match — the extras roll-up source. The service attributes these to their parent
/// show folder rather than rendering them as individual needs-review rows.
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

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct HealthItem {
    pub id: ItemId,
    pub title: Option<String>,
    pub path: String,
    /// Whether the row is a music track (has an album) vs a movie — lets the
    /// manual-resolve dialog pick the right default provider for it.
    pub is_track: bool,
    /// Why the item is in its bucket — `needs_review` | `fallback` | `missing`;
    /// only the needs-review queries populate it.
    #[sqlx(default)]
    pub reason: Option<String>,
}
