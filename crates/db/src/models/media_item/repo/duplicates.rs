//! MediaItem repository — duplicate detection.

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
    if group_key.starts_with("size:") {
        // Compare the reconstructed key string rather than parsing the
        // duration back to f64 — SQLite renders REAL to text with limited
        // precision, so a round-tripped float would miss members.
        return sqlx::query_scalar::<_, ItemId>(
            "SELECT mi.id FROM media_items mi \
             JOIN media_technical_info ti ON ti.media_item_id = mi.id \
             WHERE 'size:' || mi.size || ':' || ti.duration_seconds = ?1 \
               AND mi.missing_since IS NULL \
               AND NOT EXISTS (SELECT 1 FROM media_metadata emm \
                               WHERE emm.media_item_id = mi.id \
                                 AND emm.provider IS NOT NULL AND emm.provider <> 'fallback' \
                                 AND emm.provider_id IS NOT NULL) \
               AND NOT EXISTS (SELECT 1 FROM duplicate_resolutions dr WHERE dr.group_key = ?1) \
             LIMIT ?2",
        )
        .bind(group_key)
        .bind(limit)
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()));
    }
    Err(ModelError::InvalidModel("unknown duplicate group key"))
}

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
