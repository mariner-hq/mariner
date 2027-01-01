use super::*;

struct HealthItemRow {
    id: ItemId,
    title: Option<String>,
    path: String,
    is_track: bool,
}

impl HealthItemRow {
    fn into_health_item(self) -> HealthItem {
        HealthItem {
            id: self.id,
            title: self.title,
            path: self.path,
            is_track: self.is_track,
            reason: None,
        }
    }
}

struct HealthItemWithReasonRow {
    id: ItemId,
    title: Option<String>,
    path: String,
    is_track: bool,
    reason: Option<String>,
}

impl HealthItemWithReasonRow {
    fn into_health_item(self) -> HealthItem {
        HealthItem {
            id: self.id,
            title: self.title,
            path: self.path,
            is_track: self.is_track,
            reason: self.reason,
        }
    }
}

pub(crate) fn push_unmatched_items(qb: &mut QueryBuilder<Sqlite>, movie_only: bool) {
    qb.push(" FROM media_items mi JOIN libraries l ON l.id = mi.library_id \
             LEFT JOIN media_metadata mm ON mm.media_item_id = mi.id \
             LEFT JOIN metadata_overrides ov ON ov.media_item_id = mi.id AND ov.field_name = 'title' \
             WHERE mi.season_id IS NULL AND mi.missing_since IS NULL ");
    if movie_only {
        qb.push(" AND l.type = 'movie' ");
    }
    qb.push(" AND ").push(UNMATCHED_ITEM).push(
        " AND (TRIM(COALESCE(mm.title, '')) <> '' \
               OR TRIM(COALESCE(ov.override_value, '')) <> '')",
    );
}

pub async fn unmatched_items(pool: &SqlitePool) -> Result<(i64, Vec<HealthItem>), ModelError> {
    let mut qb = QueryBuilder::new(
        "SELECT COUNT(*) OVER () AS total, mi.id, \
        COALESCE(ov.override_value, mm.title) AS title, mi.path, mi.album_id IS NOT NULL AS is_track",
    );
    push_unmatched_items(&mut qb, false);
    qb.push(" ORDER BY mi.updated_at DESC, mi.id LIMIT 50");
    health_sample(pool, qb).await
}

/// Count the full bucket before capping its preview, in the same snapshot.
pub(crate) async fn health_sample<T>(
    pool: &SqlitePool,
    mut qb: QueryBuilder<Sqlite>,
) -> Result<(i64, Vec<T>), ModelError>
where
    T: for<'r> sqlx::FromRow<'r, sqlx::sqlite::SqliteRow> + Send + Unpin,
{
    use sqlx::Row;
    let rows = qb
        .build()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    let total = match rows.first() {
        Some(row) => row
            .try_get("total")
            .map_err(|e| ModelError::DatabaseError(e.to_string()))?,
        None => 0,
    };
    let items = rows
        .iter()
        .map(T::from_row)
        .collect::<Result<Vec<_>, sqlx::Error>>()
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok((total, items))
}

pub async fn find_missing(pool: &SqlitePool, limit: i64) -> Result<Vec<HealthItem>, ModelError> {
    let rows = sqlx::query_as!(
        HealthItemRow,
        "SELECT mi.id AS \"id!: ItemId\", mm.title AS \"title?: String\", mi.path AS \"path!: String\", \
             CASE WHEN mi.album_id IS NOT NULL THEN 1 ELSE 0 END AS \"is_track!: bool\" \
         FROM media_items mi \
         LEFT JOIN media_metadata mm ON mm.media_item_id = mi.id \
         WHERE mi.missing_since IS NOT NULL \
         ORDER BY mi.updated_at DESC LIMIT ?1",
        limit
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(rows
        .into_iter()
        .map(HealthItemRow::into_health_item)
        .collect())
}

/// Non-episode items whose provider metadata is flagged `needs_review`; episodes
/// roll up into their show instead.
pub async fn find_needs_review(
    pool: &SqlitePool,
    limit: i64,
) -> Result<Vec<HealthItem>, ModelError> {
    let rows = sqlx::query_as!(
        HealthItemRow,
        "SELECT mi.id AS \"id!: ItemId\", mm.title AS \"title?: String\", mi.path AS \"path!: String\", \
             CASE WHEN mi.album_id IS NOT NULL THEN 1 ELSE 0 END AS \"is_track!: bool\" \
         FROM media_metadata mm \
         JOIN media_items mi ON mi.id = mm.media_item_id \
         WHERE mm.needs_review = 1 AND mi.season_id IS NULL \
         ORDER BY mm.updated_at DESC LIMIT ?1",
        limit
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(rows
        .into_iter()
        .map(HealthItemRow::into_health_item)
        .collect())
}

/// Non-episode items stuck on a filename-title fallback row (`provider =
/// 'fallback'`) — enrichment failed and a later enrich has not replaced it. Episodes
/// roll up into their show instead.
pub async fn find_fallback_metadata(
    pool: &SqlitePool,
    limit: i64,
) -> Result<Vec<HealthItem>, ModelError> {
    let rows = sqlx::query_as!(
        HealthItemRow,
        "SELECT mi.id AS \"id!: ItemId\", mm.title AS \"title?: String\", mi.path AS \"path!: String\", \
             CASE WHEN mi.album_id IS NOT NULL THEN 1 ELSE 0 END AS \"is_track!: bool\" \
         FROM media_metadata mm \
         JOIN media_items mi ON mi.id = mm.media_item_id \
         WHERE mm.provider = 'fallback' AND mi.season_id IS NULL AND mm.needs_review = 0 \
         ORDER BY mm.updated_at DESC LIMIT ?1",
        limit
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(rows
        .into_iter()
        .map(HealthItemRow::into_health_item)
        .collect())
}

/// Present-file episode collisions, joined with the winner path and the
/// claimed show/season for the admin health surface.
pub async fn scan_collisions(
    pool: &SqlitePool,
    limit: i64,
) -> Result<(i64, Vec<ScanCollisionView>), ModelError> {
    let mut qb = QueryBuilder::new(
        "SELECT COUNT(*) OVER () AS total, c.library_id, c.winner_item_id, \
                mi.path AS winner_path, c.loser_path, s.title AS show_title, \
                ts.season_number AS season_number, c.episode_number \
         FROM scan_collisions c \
         JOIN media_items mi ON mi.id = c.winner_item_id \
         LEFT JOIN tv_seasons ts ON ts.id = c.season_id \
         LEFT JOIN tv_shows s ON s.id = ts.show_id \
         ORDER BY s.title, ts.season_number, c.episode_number, c.loser_path LIMIT ",
    );
    qb.push_bind(limit);
    health_sample(pool, qb).await
}

/// Present items in movie-type libraries (the overview's "Movies" tile). Defined
/// by library type, not row shape — music items also have NULL season/album.
pub async fn count_movies(pool: &SqlitePool) -> Result<i64, ModelError> {
    let count = sqlx::query_scalar!(
        "SELECT COUNT(*) AS \"count!: i64\" FROM media_items mi \
         JOIN libraries l ON l.id = mi.library_id \
         WHERE l.type = 'movie' AND mi.missing_since IS NULL"
    )
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(count)
}

/// Count present non-episode items missing metadata: unenriched items, or a
/// matched movie whose provider supplied no poster; episodes roll up into
/// their show.
pub async fn count_missing_metadata(pool: &SqlitePool) -> Result<i64, ModelError> {
    let count = sqlx::query_scalar!(
        "SELECT COUNT(*) AS \"count!: i64\" FROM media_items mi \
         JOIN libraries l ON l.id = mi.library_id \
         LEFT JOIN media_metadata mm ON mm.media_item_id = mi.id \
         WHERE mi.missing_since IS NULL AND mi.season_id IS NULL \
           AND (mm.id IS NULL \
                OR (l.type = 'movie' AND mm.provider IS NOT NULL \
                    AND mm.provider <> 'fallback' AND mm.needs_review = 0 \
                    AND mm.poster_url IS NULL))"
    )
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(count)
}

/// Present non-episode items with no metadata row (or a matched movie with no
/// poster), newest first (the health page's media-items bucket); episodes roll
/// up into their show.
pub async fn find_missing_metadata(
    pool: &SqlitePool,
    limit: i64,
) -> Result<Vec<HealthItem>, ModelError> {
    let rows = sqlx::query_as!(
        HealthItemRow,
        "SELECT mi.id AS \"id!: ItemId\", mm.title AS \"title?: String\", mi.path AS \"path!: String\", \
             CASE WHEN mi.album_id IS NOT NULL THEN 1 ELSE 0 END AS \"is_track!: bool\" \
         FROM media_items mi \
         JOIN libraries l ON l.id = mi.library_id \
         LEFT JOIN media_metadata mm ON mm.media_item_id = mi.id \
         WHERE mi.missing_since IS NULL AND mi.season_id IS NULL \
           AND (mm.id IS NULL \
                OR (l.type = 'movie' AND mm.provider IS NOT NULL \
                    AND mm.provider <> 'fallback' AND mm.needs_review = 0 \
                    AND mm.poster_url IS NULL)) \
         ORDER BY mi.updated_at DESC LIMIT ?1",
        limit
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(rows
        .into_iter()
        .map(HealthItemRow::into_health_item)
        .collect())
}

/// Count present items in MOVIE-type libraries that still need a metadata match —
/// flagged `needs_review`, stuck on a fallback row, or never enriched. Scoped by
/// library type so TV-library standalone files never leak into the movie count.
pub async fn count_needs_review_movies(pool: &SqlitePool) -> Result<i64, ModelError> {
    let count = sqlx::query_scalar!(
        "SELECT COUNT(*) AS \"count!: i64\" FROM media_items mi \
         JOIN libraries l ON l.id = mi.library_id \
         LEFT JOIN media_metadata mm ON mm.media_item_id = mi.id \
         WHERE l.type = 'movie' AND mi.missing_since IS NULL \
           AND (mm.id IS NULL OR mm.provider = 'fallback' OR mm.needs_review = 1 \
                OR mm.poster_url IS NULL)"
    )
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(count)
}

/// Present items in MOVIE-type libraries that still need a metadata match, with
/// their bucket reason; paginated, newest first.
pub async fn find_needs_review_movies(
    pool: &SqlitePool,
    limit: i64,
    offset: i64,
) -> Result<Vec<HealthItem>, ModelError> {
    let rows = sqlx::query_as!(
        HealthItemWithReasonRow,
        "SELECT mi.id AS \"id!: ItemId\", mm.title AS \"title?: String\", mi.path AS \"path!: String\", \
             CASE WHEN mi.album_id IS NOT NULL THEN 1 ELSE 0 END AS \"is_track!: bool\", \
             CASE WHEN mm.needs_review = 1 THEN 'needs_review' \
                  WHEN mm.provider = 'fallback' THEN 'fallback' \
                  ELSE 'missing' END AS \"reason?: String\" \
         FROM media_items mi \
         JOIN libraries l ON l.id = mi.library_id \
         LEFT JOIN media_metadata mm ON mm.media_item_id = mi.id \
         WHERE l.type = 'movie' AND mi.missing_since IS NULL \
           AND (mm.id IS NULL OR mm.provider = 'fallback' OR mm.needs_review = 1 \
                OR mm.poster_url IS NULL) \
         ORDER BY mi.updated_at DESC, mi.id DESC LIMIT ?1 OFFSET ?2",
        limit,
        offset
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(rows
        .into_iter()
        .map(HealthItemWithReasonRow::into_health_item)
        .collect())
}

/// Standalone items (no season) in TV-type libraries that still need a metadata
/// match — the extras roll-up source. The service attributes these to their parent
/// show folder rather than rendering them as individual needs-review rows.
pub async fn find_tv_library_standalone_issues(
    pool: &SqlitePool,
) -> Result<Vec<HealthItem>, ModelError> {
    let rows = sqlx::query_as!(
        HealthItemWithReasonRow,
        "SELECT mi.id AS \"id!: ItemId\", mm.title AS \"title?: String\", mi.path AS \"path!: String\", \
             CASE WHEN mi.album_id IS NOT NULL THEN 1 ELSE 0 END AS \"is_track!: bool\", \
             CASE WHEN mm.needs_review = 1 THEN 'needs_review' \
                  WHEN mm.provider = 'fallback' THEN 'fallback' \
                  ELSE 'missing' END AS \"reason?: String\" \
         FROM media_items mi \
         JOIN libraries l ON l.id = mi.library_id \
         LEFT JOIN media_metadata mm ON mm.media_item_id = mi.id \
         WHERE l.type = 'tv' AND mi.season_id IS NULL AND mi.missing_since IS NULL \
           AND (mm.id IS NULL OR mm.provider = 'fallback' OR mm.needs_review = 1) \
         ORDER BY mi.updated_at DESC"
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(rows
        .into_iter()
        .map(HealthItemWithReasonRow::into_health_item)
        .collect())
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
