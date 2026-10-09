//! MediaItem repository — health.

use super::*;

/// Probable duplicate detection. Identity-first:
/// items sharing a real `(provider, provider_id)` are the same title encoded
/// differently. Unenriched rows fall back to `(size, duration_seconds)`. Each
/// group carries a canonical `group_key` (for durable resolution) and the
/// `reason` tier that formed it. Groups the admin has resolved are excluded by
/// an anti-join against `duplicate_resolutions`. Capped at `max_groups` /
/// `max_items_per_group`.
pub async fn find_duplicate_groups(
    pool: &SqlitePool,
    max_groups: i64,
    max_items_per_group: i64,
) -> Result<Vec<(DuplicateGroup, Vec<DuplicateItem>)>, ModelError> {
    let mut groups = find_identity_duplicate_groups(pool, max_groups, max_items_per_group).await?;
    let seen_ids: Vec<ItemId> = groups
        .iter()
        .flat_map(|(_, items)| items.iter().map(|item| item.id.clone()))
        .collect();
    let remaining = max_groups - groups.len() as i64;
    if remaining > 0 {
        groups.extend(
            find_size_duration_duplicate_groups(pool, remaining, max_items_per_group, &seen_ids)
                .await?,
        );
    }
    Ok(groups)
}

/// A duplicate group's member as fetched — one flat row per member. The group
/// key and true `item_count` repeat across the members' rows.
#[derive(Debug, sqlx::FromRow)]
struct RankedDuplicateItem {
    id: ItemId,
    title: Option<String>,
    path: String,
    library_name: String,
    size: i64,
    duration_seconds: f64,
    group_key: String,
    item_count: i64,
}

/// Re-group flat ranked rows into `(group, members)` pairs. The query orders
/// each group's rows contiguously, so a single pass suffices.
fn assemble_duplicate_groups(
    rows: Vec<RankedDuplicateItem>,
    reason: &str,
) -> Vec<(DuplicateGroup, Vec<DuplicateItem>)> {
    let mut result: Vec<(DuplicateGroup, Vec<DuplicateItem>)> = Vec::new();
    let mut current: Option<(String, i64, i64, f64, Vec<DuplicateItem>)> = None;
    for row in rows {
        let same_group = current
            .as_ref()
            .is_some_and(|(key, ..)| key == &row.group_key);
        if !same_group {
            if let Some((group_key, item_count, size, duration_seconds, items)) = current.take() {
                result.push((
                    DuplicateGroup {
                        group_key,
                        reason: reason.to_owned(),
                        size,
                        duration_seconds,
                        item_count,
                    },
                    items,
                ));
            }
            current = Some((
                row.group_key.clone(),
                row.item_count,
                row.size,
                row.duration_seconds,
                Vec::new(),
            ));
        }
        if let Some((_, _, _, _, items)) = current.as_mut() {
            items.push(DuplicateItem {
                id: row.id,
                title: row.title,
                path: row.path,
                library_name: row.library_name,
                size: row.size,
            });
        }
    }
    if let Some((group_key, item_count, size, duration_seconds, items)) = current {
        result.push((
            DuplicateGroup {
                group_key,
                reason: reason.to_owned(),
                size,
                duration_seconds,
                item_count,
            },
            items,
        ));
    }
    result
}

/// Push `AND mi.id NOT IN (<ids>)` for a non-empty item-id list.
fn push_id_exclusion(builder: &mut QueryBuilder<Sqlite>, ids: &[ItemId]) {
    if ids.is_empty() {
        return;
    }
    builder.push(" AND mi.id NOT IN (");
    let mut separated = builder.separated(", ");
    for id in ids {
        separated.push_bind(id.clone());
    }
    separated.push_unseparated(")");
}

/// Tier 1: items sharing a real `(provider, provider_id)` — same title across
/// encodes. `group_key` is `identity:<provider>:<provider_id>`.
async fn find_identity_duplicate_groups(
    pool: &SqlitePool,
    max_groups: i64,
    max_items_per_group: i64,
) -> Result<Vec<(DuplicateGroup, Vec<DuplicateItem>)>, ModelError> {
    let mut builder = QueryBuilder::<Sqlite>::new(
        "WITH ident(provider, provider_id, item_count) AS (\
           SELECT mm.provider, mm.provider_id, COUNT(*) \
           FROM media_metadata mm \
           JOIN media_items mi ON mi.id = mm.media_item_id \
           WHERE mi.missing_since IS NULL \
             AND mm.provider IS NOT NULL AND mm.provider <> 'fallback' \
             AND mm.provider_id IS NOT NULL \
             AND NOT EXISTS (SELECT 1 FROM duplicate_resolutions dr \
                             WHERE dr.group_key = 'identity:' || mm.provider || ':' || mm.provider_id)",
    );
    builder.push(
        " GROUP BY mm.provider, mm.provider_id HAVING COUNT(*) > 1 \
           ORDER BY COUNT(*) DESC, mm.provider, mm.provider_id LIMIT ",
    );
    builder.push_bind(max_groups);
    builder.push(
        "), ranked AS (\
           SELECT mi.id AS id, mm.title AS title, mi.path AS path, \
                  l.name AS library_name, mi.size AS size, \
                  COALESCE(ti.duration_seconds, 0.0) AS duration_seconds, \
                  'identity:' || mm.provider || ':' || mm.provider_id AS group_key, \
                  d.item_count AS item_count, \
                  ROW_NUMBER() OVER (PARTITION BY mm.provider, mm.provider_id ORDER BY l.name, mi.path) AS rn \
           FROM media_metadata mm \
           JOIN media_items mi ON mi.id = mm.media_item_id \
           JOIN libraries l ON l.id = mi.library_id \
           LEFT JOIN media_technical_info ti ON ti.media_item_id = mi.id \
           JOIN ident d ON d.provider = mm.provider AND d.provider_id = mm.provider_id \
           WHERE mi.missing_since IS NULL\
         ) \
         SELECT id, title, path, library_name, size, duration_seconds, group_key, item_count \
         FROM ranked WHERE rn <= ",
    );
    builder.push_bind(max_items_per_group);
    builder.push(" ORDER BY item_count DESC, group_key, library_name, path");

    let rows = builder
        .build_query_as::<RankedDuplicateItem>()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(assemble_duplicate_groups(rows, "identity"))
}

/// Tier 2: present, probed, **unenriched** items sharing `(size,
/// duration_seconds)`. Enriched items are covered by the identity tier, so they
/// are excluded here even when they merely share size+duration. Resolved groups
/// are excluded by the anti-join. `group_key` is `size:<size>:<duration>`.
async fn find_size_duration_duplicate_groups(
    pool: &SqlitePool,
    max_groups: i64,
    max_items_per_group: i64,
    exclude_ids: &[ItemId],
) -> Result<Vec<(DuplicateGroup, Vec<DuplicateItem>)>, ModelError> {
    let mut builder = QueryBuilder::<Sqlite>::new(
        "WITH dups(size, duration_seconds, item_count) AS (\
           SELECT mi.size, ti.duration_seconds, COUNT(*) \
           FROM media_items mi \
           JOIN media_technical_info ti ON ti.media_item_id = mi.id \
           WHERE mi.missing_since IS NULL AND ti.duration_seconds IS NOT NULL \
             AND NOT EXISTS (SELECT 1 FROM media_metadata mm \
                             WHERE mm.media_item_id = mi.id \
                               AND mm.provider IS NOT NULL AND mm.provider <> 'fallback' \
                               AND mm.provider_id IS NOT NULL) \
             AND NOT EXISTS (SELECT 1 FROM duplicate_resolutions dr \
                             WHERE dr.group_key = 'size:' || mi.size || ':' || ti.duration_seconds)",
    );
    push_id_exclusion(&mut builder, exclude_ids);
    builder.push(
        " GROUP BY mi.size, ti.duration_seconds HAVING COUNT(*) > 1 \
           ORDER BY COUNT(*) DESC, mi.size DESC LIMIT ",
    );
    builder.push_bind(max_groups);
    builder.push(
        "), ranked AS (\
           SELECT mi.id AS id, mm.title AS title, mi.path AS path, \
                  l.name AS library_name, mi.size AS size, \
                  ti.duration_seconds AS duration_seconds, \
                  'size:' || mi.size || ':' || ti.duration_seconds AS group_key, \
                  d.item_count AS item_count, \
                  ROW_NUMBER() OVER (PARTITION BY mi.size, ti.duration_seconds ORDER BY l.name, mi.path) AS rn \
           FROM media_items mi \
           JOIN media_technical_info ti ON ti.media_item_id = mi.id \
           LEFT JOIN media_metadata mm ON mm.media_item_id = mi.id \
           JOIN libraries l ON l.id = mi.library_id \
           JOIN dups d ON d.size = mi.size AND d.duration_seconds = ti.duration_seconds \
           WHERE mi.missing_since IS NULL \
             AND NOT EXISTS (SELECT 1 FROM media_metadata emm \
                             WHERE emm.media_item_id = mi.id \
                               AND emm.provider IS NOT NULL AND emm.provider <> 'fallback' \
                               AND emm.provider_id IS NOT NULL)",
    );
    push_id_exclusion(&mut builder, exclude_ids);
    builder.push(
        ") \
         SELECT id, title, path, library_name, size, duration_seconds, group_key, item_count \
         FROM ranked WHERE rn <= ",
    );
    builder.push_bind(max_items_per_group);
    builder.push(" ORDER BY item_count DESC, size DESC, duration_seconds DESC, library_name, path");

    let rows = builder
        .build_query_as::<RankedDuplicateItem>()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(assemble_duplicate_groups(rows, "size_duration"))
}

/// The member ids of the duplicate group named by its canonical `group_key`,
/// without running the full detection scan. Parses the key
/// (`identity:<provider>:<provider_id>` / `size:<size>:<duration>`).
pub async fn find_group_member_ids(
    pool: &SqlitePool,
    group_key: &str,
    limit: i64,
) -> Result<Vec<ItemId>, ModelError> {
    if let Some(rest) = group_key.strip_prefix("identity:") {
        let (provider, provider_id) = rest
            .split_once(':')
            .ok_or(ModelError::InvalidModel("invalid identity group key"))?;
        return sqlx::query_scalar::<_, ItemId>(
            "SELECT mi.id FROM media_metadata mm \
             JOIN media_items mi ON mi.id = mm.media_item_id \
             WHERE mm.provider = ?1 AND mm.provider_id = ?2 \
               AND mm.provider IS NOT NULL AND mm.provider <> 'fallback' \
               AND mm.provider_id IS NOT NULL AND mi.missing_since IS NULL \
               AND NOT EXISTS (SELECT 1 FROM duplicate_resolutions dr WHERE dr.group_key = ?3) \
             LIMIT ?4",
        )
        .bind(provider)
        .bind(provider_id)
        .bind(group_key)
        .bind(limit)
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()));
    }
    if let Some(rest) = group_key.strip_prefix("size:") {
        let (size, duration) = rest
            .split_once(':')
            .ok_or(ModelError::InvalidModel("invalid size group key"))?;
        let size: i64 = size
            .parse()
            .map_err(|_| ModelError::InvalidModel("invalid size group key"))?;
        let duration: f64 = duration
            .parse()
            .map_err(|_| ModelError::InvalidModel("invalid size group key"))?;
        return sqlx::query_scalar::<_, ItemId>(
            "SELECT mi.id FROM media_items mi \
             JOIN media_technical_info ti ON ti.media_item_id = mi.id \
             WHERE mi.size = ?1 AND ti.duration_seconds = ?2 AND mi.missing_since IS NULL \
               AND NOT EXISTS (SELECT 1 FROM media_metadata emm \
                               WHERE emm.media_item_id = mi.id \
                                 AND emm.provider IS NOT NULL AND emm.provider <> 'fallback' \
                                 AND emm.provider_id IS NOT NULL) \
             LIMIT ?3",
        )
        .bind(size)
        .bind(duration)
        .bind(limit)
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()));
    }
    Err(ModelError::InvalidModel("unknown duplicate group key"))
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
/// A group of duplicate media items — same provider identity, or (for
/// unenriched rows) the same probed duration and file size.
#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
pub struct DuplicateGroup {
    /// Canonical identity: `identity:<provider>:<provider_id>` or
    /// `size:<size>:<duration>`. Durable across rescans — the resolution key.
    pub group_key: String,
    /// Which tier formed the group: `identity` or `size_duration`.
    pub reason: String,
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
