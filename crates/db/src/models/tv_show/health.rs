use super::model::EpisodeGapShow;
use crate::ShowId;
use crate::models::error::ModelError;
use sqlx::SqlitePool;

/// A health-check row for a show. The bucket-specific raw columns are selected by
/// whichever bucket query produced the row (the others stay default) and folded
/// into the human-readable `reason` the API/web render.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct ShowHealthItem {
    pub id: ShowId,
    pub title: String,
    /// Short human-readable reason — e.g. "missing poster", "3 episodes without
    /// metadata"; empty when no specific reason applies.
    #[sqlx(default)]
    pub reason: String,
    /// Present episodes with missing/fallback/needs-review metadata.
    #[sqlx(default)]
    incomplete_episodes: i64,
    /// The show has no poster.
    #[sqlx(default)]
    missing_poster: bool,
    /// Episodes flagged needs-review.
    #[sqlx(default)]
    flagged_episodes: i64,
    /// Episodes stuck on a filename-title fallback row.
    #[sqlx(default)]
    fallback_episodes: i64,
    /// Standalone TV-library files (extras, unparseable) attributed to this show's
    /// folder — an info badge, not a needs-review count; 0 when absent.
    #[sqlx(default)]
    pub unassigned_extras: i64,
}

impl ShowHealthItem {
    /// Fold the missing-metadata bucket's raw columns into `reason`.
    fn fold_missing_reason(&mut self) {
        let mut parts: Vec<String> = Vec::new();
        if self.missing_poster {
            parts.push("missing poster".to_owned());
        }
        if self.incomplete_episodes > 0 {
            parts.push(format!(
                "{} episode{} without metadata",
                self.incomplete_episodes,
                if self.incomplete_episodes == 1 {
                    ""
                } else {
                    "s"
                }
            ));
        }
        self.reason = parts.join(" · ");
    }

    /// Fold the needs-review / fallback buckets' `flagged_episodes` into `reason`
    /// with the given verb.
    fn fold_flagged_reason(&mut self, verb: &str) {
        if self.flagged_episodes > 0 {
            self.reason = format!(
                "{} episode{} {verb}",
                self.flagged_episodes,
                if self.flagged_episodes == 1 { "" } else { "s" }
            );
        }
    }

    /// Fold ALL of the unified needs-review bucket's raw columns into `reason`:
    /// poster, then the incomplete count, then the two specific markers.
    fn fold_unified_reason(&mut self) {
        let mut parts: Vec<String> = Vec::new();
        if self.missing_poster {
            parts.push("missing poster".to_owned());
        }
        if self.incomplete_episodes > 0 {
            parts.push(format!(
                "{} episode{} without metadata",
                self.incomplete_episodes,
                if self.incomplete_episodes == 1 {
                    ""
                } else {
                    "s"
                }
            ));
        }
        if self.flagged_episodes > 0 {
            parts.push(format!(
                "{} episode{} flagged for review",
                self.flagged_episodes,
                if self.flagged_episodes == 1 { "" } else { "s" }
            ));
        }
        if self.fallback_episodes > 0 {
            parts.push(format!(
                "{} episode{} on filename fallback",
                self.fallback_episodes,
                if self.fallback_episodes == 1 { "" } else { "s" }
            ));
        }
        self.reason = parts.join(" · ");
    }
}

/// Shows missing enrichment — no poster, or any present episode has no metadata
/// row / a bare fallback / a review flag. Episodes roll up so the admin manages at
/// show level; null season names are tolerated (providers routinely omit them, and
/// requiring one would leave the show stuck in this bucket forever).
pub async fn find_missing_metadata(
    pool: &SqlitePool,
    limit: i64,
) -> Result<Vec<ShowHealthItem>, ModelError> {
    struct MissingMetadataRow {
        id: ShowId,
        title: String,
        missing_poster: bool,
        incomplete_episodes: i64,
    }
    let rows = sqlx::query_as!(
        MissingMetadataRow,
        "SELECT s.id AS \"id!: ShowId\", s.title AS \"title!: String\", \
                (s.poster_url IS NULL) AS \"missing_poster!: bool\", \
                (SELECT COUNT(*) FROM tv_seasons tvs \
                   JOIN media_items mi ON mi.season_id = tvs.id \
                   LEFT JOIN media_metadata mm ON mm.media_item_id = mi.id \
                  WHERE tvs.show_id = s.id \
                    AND mi.missing_since IS NULL \
                    AND (mm.media_item_id IS NULL \
                         OR mm.provider = 'fallback' \
                         OR mm.needs_review = 1)) AS \"incomplete_episodes!: i64\" \
         FROM tv_shows s \
         WHERE s.poster_url IS NULL \
            OR EXISTS (SELECT 1 FROM tv_seasons tvs \
                       JOIN media_items mi ON mi.season_id = tvs.id \
                       LEFT JOIN media_metadata mm ON mm.media_item_id = mi.id \
                       WHERE tvs.show_id = s.id \
                         AND mi.missing_since IS NULL \
                         AND (mm.media_item_id IS NULL \
                              OR mm.provider = 'fallback' \
                              OR mm.needs_review = 1)) \
         ORDER BY s.updated_at DESC LIMIT ?1",
        limit
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(rows
        .into_iter()
        .map(|row| {
            let mut item = ShowHealthItem {
                id: row.id,
                title: row.title,
                reason: String::new(),
                incomplete_episodes: row.incomplete_episodes,
                missing_poster: row.missing_poster,
                flagged_episodes: 0,
                fallback_episodes: 0,
                unassigned_extras: 0,
            };
            item.fold_missing_reason();
            item
        })
        .collect())
}

/// Count shows missing enrichment (same predicate as [`find_missing_metadata`]).
pub async fn count_missing_metadata(pool: &SqlitePool) -> Result<i64, ModelError> {
    sqlx::query_scalar!(
        "SELECT COUNT(*) AS \"count!: i64\" FROM tv_shows s \
         WHERE s.poster_url IS NULL \
            OR EXISTS (SELECT 1 FROM tv_seasons tvs \
                       JOIN media_items mi ON mi.season_id = tvs.id \
                       LEFT JOIN media_metadata mm ON mm.media_item_id = mi.id \
                       WHERE tvs.show_id = s.id \
                         AND mi.missing_since IS NULL \
                         AND (mm.media_item_id IS NULL \
                              OR mm.provider = 'fallback' \
                              OR mm.needs_review = 1))"
    )
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Shows with at least one episode flagged `needs_review` — episodes roll up so the
/// admin reviews the show once. Show metadata has no `needs_review` of its own, so
/// the predicate keys off episode metadata rows.
pub async fn find_needs_review_shows(
    pool: &SqlitePool,
    limit: i64,
) -> Result<Vec<ShowHealthItem>, ModelError> {
    struct FlaggedRow {
        id: ShowId,
        title: String,
        flagged_episodes: i64,
    }
    let rows = sqlx::query_as!(
        FlaggedRow,
        "SELECT s.id AS \"id!: ShowId\", s.title AS \"title!: String\", \
                (SELECT COUNT(*) FROM tv_seasons tvs \
                   JOIN media_items mi ON mi.season_id = tvs.id \
                   JOIN media_metadata mm ON mm.media_item_id = mi.id \
                  WHERE tvs.show_id = s.id AND mm.needs_review = 1) AS \"flagged_episodes!: i64\" \
         FROM tv_shows s \
         WHERE EXISTS (SELECT 1 FROM tv_seasons tvs \
                       JOIN media_items mi ON mi.season_id = tvs.id \
                       JOIN media_metadata mm ON mm.media_item_id = mi.id \
                       WHERE tvs.show_id = s.id AND mm.needs_review = 1) \
         ORDER BY s.updated_at DESC LIMIT ?1",
        limit
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(rows
        .into_iter()
        .map(|row| {
            let mut item = ShowHealthItem {
                id: row.id,
                title: row.title,
                reason: String::new(),
                incomplete_episodes: 0,
                missing_poster: false,
                flagged_episodes: row.flagged_episodes,
                fallback_episodes: 0,
                unassigned_extras: 0,
            };
            item.fold_flagged_reason("flagged for review");
            item
        })
        .collect())
}

/// Count shows with at least one episode flagged `needs_review` (same predicate
/// as [`find_needs_review_shows`](Self::find_needs_review_shows)).
pub async fn count_needs_review_shows(pool: &SqlitePool) -> Result<i64, ModelError> {
    sqlx::query_scalar!(
        "SELECT COUNT(*) AS \"count!: i64\" FROM tv_shows s \
         WHERE EXISTS (SELECT 1 FROM tv_seasons tvs \
                       JOIN media_items mi ON mi.season_id = tvs.id \
                       JOIN media_metadata mm ON mm.media_item_id = mi.id \
                       WHERE tvs.show_id = s.id AND mm.needs_review = 1)"
    )
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Shows with at least one episode stuck on a filename-title fallback row; episodes
/// roll up so the admin re-matches the whole show once.
pub async fn find_fallback_shows(
    pool: &SqlitePool,
    limit: i64,
) -> Result<Vec<ShowHealthItem>, ModelError> {
    struct FallbackRow {
        id: ShowId,
        title: String,
        flagged_episodes: i64,
    }
    let rows = sqlx::query_as!(
        FallbackRow,
        "SELECT s.id AS \"id!: ShowId\", s.title AS \"title!: String\", \
                (SELECT COUNT(*) FROM tv_seasons tvs \
                   JOIN media_items mi ON mi.season_id = tvs.id \
                   JOIN media_metadata mm ON mm.media_item_id = mi.id \
                  WHERE tvs.show_id = s.id AND mm.provider = 'fallback' AND mm.needs_review = 0) AS \"flagged_episodes!: i64\" \
         FROM tv_shows s \
         WHERE EXISTS (SELECT 1 FROM tv_seasons tvs \
                       JOIN media_items mi ON mi.season_id = tvs.id \
                       JOIN media_metadata mm ON mm.media_item_id = mi.id \
                       WHERE tvs.show_id = s.id AND mm.provider = 'fallback' AND mm.needs_review = 0) \
         ORDER BY s.updated_at DESC LIMIT ?1",
        limit
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(rows
        .into_iter()
        .map(|row| {
            let mut item = ShowHealthItem {
                id: row.id,
                title: row.title,
                reason: String::new(),
                incomplete_episodes: 0,
                missing_poster: false,
                flagged_episodes: row.flagged_episodes,
                fallback_episodes: 0,
                unassigned_extras: 0,
            };
            item.fold_flagged_reason("on filename fallback");
            item
        })
        .collect())
}

/// Count shows with at least one episode carrying a fallback row (same predicate
/// as [`find_fallback_shows`](Self::find_fallback_shows)).
pub async fn count_fallback_shows(pool: &SqlitePool) -> Result<i64, ModelError> {
    sqlx::query_scalar!(
        "SELECT COUNT(*) AS \"count!: i64\" FROM tv_shows s \
         WHERE EXISTS (SELECT 1 FROM tv_seasons tvs \
                       JOIN media_items mi ON mi.season_id = tvs.id \
                       JOIN media_metadata mm ON mm.media_item_id = mi.id \
                       WHERE tvs.show_id = s.id AND mm.provider = 'fallback' AND mm.needs_review = 0)"
    )
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Shows in the unified needs-review bucket, paginated newest first. The union's
/// predicate collapses to the missing-metadata one (a needs-review or fallback
/// episode row lacks real metadata), so a show qualifies when it has no poster or
/// any present episode lacks real metadata; per-bucket sub-counts let the reason
/// line distinguish the cases.
pub async fn find_needs_review_shows_paginated(
    pool: &SqlitePool,
    limit: i64,
    offset: i64,
) -> Result<Vec<ShowHealthItem>, ModelError> {
    struct PaginatedShowRow {
        id: ShowId,
        title: String,
        missing_poster: bool,
        incomplete_episodes: i64,
        flagged_episodes: i64,
        fallback_episodes: i64,
    }
    let rows = sqlx::query_as!(
        PaginatedShowRow,
        "SELECT s.id AS \"id!: ShowId\", s.title AS \"title!: String\", \
                (s.poster_url IS NULL) AS \"missing_poster!: bool\", \
                (SELECT COUNT(*) FROM tv_seasons tvs \
                   JOIN media_items mi ON mi.season_id = tvs.id \
                   LEFT JOIN media_metadata mm ON mm.media_item_id = mi.id \
                  WHERE tvs.show_id = s.id \
                    AND mi.missing_since IS NULL \
                    AND (mm.media_item_id IS NULL \
                         OR mm.provider = 'fallback' \
                         OR mm.needs_review = 1)) AS \"incomplete_episodes!: i64\", \
                (SELECT COUNT(*) FROM tv_seasons tvs \
                   JOIN media_items mi ON mi.season_id = tvs.id \
                   JOIN media_metadata mm ON mm.media_item_id = mi.id \
                  WHERE tvs.show_id = s.id AND mm.needs_review = 1) AS \"flagged_episodes!: i64\", \
                (SELECT COUNT(*) FROM tv_seasons tvs \
                   JOIN media_items mi ON mi.season_id = tvs.id \
                   JOIN media_metadata mm ON mm.media_item_id = mi.id \
                  WHERE tvs.show_id = s.id AND mm.provider = 'fallback' AND mm.needs_review = 0) AS \"fallback_episodes!: i64\" \
         FROM tv_shows s \
         WHERE s.poster_url IS NULL \
            OR EXISTS (SELECT 1 FROM tv_seasons tvs \
                       JOIN media_items mi ON mi.season_id = tvs.id \
                       LEFT JOIN media_metadata mm ON mm.media_item_id = mi.id \
                       WHERE tvs.show_id = s.id \
                         AND mi.missing_since IS NULL \
                         AND (mm.media_item_id IS NULL \
                              OR mm.provider = 'fallback' \
                              OR mm.needs_review = 1)) \
         ORDER BY s.updated_at DESC LIMIT ?1 OFFSET ?2",
        limit,
        offset
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(rows
        .into_iter()
        .map(|row| {
            let mut item = ShowHealthItem {
                id: row.id,
                title: row.title,
                reason: String::new(),
                incomplete_episodes: row.incomplete_episodes,
                missing_poster: row.missing_poster,
                flagged_episodes: row.flagged_episodes,
                fallback_episodes: row.fallback_episodes,
                unassigned_extras: 0,
            };
            item.fold_unified_reason();
            item
        })
        .collect())
}

/// Matched shows with episode-level gaps: present local episodes lacking real
/// metadata and provider episodes with no present local file, distinct regular
/// seasons from specials.
pub async fn find_episode_gap_shows(
    pool: &SqlitePool,
    limit: i64,
) -> Result<(i64, Vec<EpisodeGapShow>), ModelError> {
    #[derive(sqlx::FromRow)]
    struct RowWithTotal {
        total: i64,
        id: ShowId,
        title: String,
        unmatched_local: i64,
        provider_only: i64,
        special_gaps: i64,
    }

    let rows = sqlx::query_as!(
        RowWithTotal,
        "SELECT COUNT(*) OVER () AS \"total!: i64\", id AS \"id!: ShowId\", \
                title AS \"title!: String\", unmatched_local AS \"unmatched_local!: i64\", \
                provider_only AS \"provider_only!: i64\", special_gaps AS \"special_gaps!: i64\" \
         FROM ( \
           SELECT s.id AS id, s.title AS title, \
             (SELECT COUNT(*) FROM tv_seasons tvs \
                JOIN media_items mi ON mi.season_id = tvs.id \
                LEFT JOIN media_metadata mm ON mm.media_item_id = mi.id \
               WHERE tvs.show_id = s.id AND tvs.season_number >= 1 \
                 AND mi.library_id = s.library_id AND mi.missing_since IS NULL \
                 AND (mm.media_item_id IS NULL OR mm.provider = 'fallback' OR mm.needs_review = 1)) AS unmatched_local, \
             (SELECT COUNT(*) FROM show_provider_episode_gaps g \
               WHERE g.show_id = s.id AND g.season_number >= 1 \
                 AND NOT EXISTS (SELECT 1 FROM tv_seasons tvs \
                    JOIN media_items mi ON mi.season_id = tvs.id \
                   WHERE tvs.show_id = s.id AND tvs.season_number = g.season_number \
                     AND mi.episode_number = g.episode_number AND mi.missing_since IS NULL)) AS provider_only, \
             ((SELECT COUNT(*) FROM tv_seasons tvs \
                JOIN media_items mi ON mi.season_id = tvs.id \
                LEFT JOIN media_metadata mm ON mm.media_item_id = mi.id \
               WHERE tvs.show_id = s.id AND tvs.season_number < 1 \
                 AND mi.library_id = s.library_id AND mi.missing_since IS NULL \
                 AND (mm.media_item_id IS NULL OR mm.provider = 'fallback' OR mm.needs_review = 1)) \
              + (SELECT COUNT(*) FROM show_provider_episode_gaps g \
               WHERE g.show_id = s.id AND g.season_number < 1 \
                 AND NOT EXISTS (SELECT 1 FROM tv_seasons tvs \
                    JOIN media_items mi ON mi.season_id = tvs.id \
                   WHERE tvs.show_id = s.id AND tvs.season_number = g.season_number \
                     AND mi.episode_number = g.episode_number AND mi.missing_since IS NULL))) AS special_gaps \
           FROM tv_shows s \
           WHERE s.provider_id IS NOT NULL AND TRIM(s.provider_id) <> '' \
         ) gaps \
         WHERE unmatched_local > 0 OR provider_only > 0 OR special_gaps > 0 \
         ORDER BY title LIMIT ?1",
        limit
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    let total = rows.first().map(|r| r.total).unwrap_or(0);
    let shows = rows
        .into_iter()
        .map(|r| EpisodeGapShow {
            id: r.id,
            title: r.title,
            unmatched_local: r.unmatched_local,
            provider_only: r.provider_only,
            special_gaps: r.special_gaps,
        })
        .collect();
    Ok((total, shows))
}

/// Capped local paths and provider slots for many shows in two batched queries
/// (no per-show N+1 on the health endpoint).
pub async fn episode_gap_details_for_shows(
    pool: &SqlitePool,
    show_ids: &[ShowId],
    limit_per_show: i64,
) -> Result<std::collections::HashMap<ShowId, (Vec<String>, Vec<String>)>, ModelError> {
    use std::collections::HashMap;
    let mut details: HashMap<ShowId, (Vec<String>, Vec<String>)> = show_ids
        .iter()
        .map(|id| (id.clone(), (Vec::new(), Vec::new())))
        .collect();
    if show_ids.is_empty() {
        return Ok(details);
    }

    let mut paths_qb = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
        "SELECT show_id, path FROM ( \
           SELECT tvs.show_id AS show_id, mi.path AS path, \
                  ROW_NUMBER() OVER (PARTITION BY tvs.show_id \
                     ORDER BY tvs.season_number, mi.episode_number, mi.path) AS rn \
           FROM tv_seasons tvs \
             JOIN media_items mi ON mi.season_id = tvs.id \
             LEFT JOIN media_metadata mm ON mm.media_item_id = mi.id \
          WHERE tvs.show_id IN (",
    );
    let mut sep = paths_qb.separated(", ");
    for id in show_ids {
        sep.push_bind(id.clone());
    }
    sep.push_unseparated(")");
    paths_qb.push(
        " AND tvs.season_number >= 1 AND mi.missing_since IS NULL \
           AND (mm.media_item_id IS NULL OR mm.provider = 'fallback' OR mm.needs_review = 1) \
         ) WHERE rn <= ",
    );
    paths_qb.push_bind(limit_per_show);
    let path_rows: Vec<(ShowId, String)> = paths_qb
        .build_query_as()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    for (show_id, path) in path_rows {
        if let Some(entry) = details.get_mut(&show_id) {
            entry.0.push(path);
        }
    }

    let mut slots_qb = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
        "SELECT show_id, slot FROM ( \
           SELECT g.show_id AS show_id, \
                  CAST(g.season_number AS TEXT) || 'x' || CAST(g.episode_number AS TEXT) AS slot, \
                  ROW_NUMBER() OVER (PARTITION BY g.show_id \
                     ORDER BY g.season_number, g.episode_number) AS rn \
           FROM show_provider_episode_gaps g \
          WHERE g.show_id IN (",
    );
    let mut sep = slots_qb.separated(", ");
    for id in show_ids {
        sep.push_bind(id.clone());
    }
    sep.push_unseparated(")");
    slots_qb.push(
        " AND g.season_number >= 1 \
          AND NOT EXISTS (SELECT 1 FROM tv_seasons tvs \
              JOIN media_items mi ON mi.season_id = tvs.id \
             WHERE tvs.show_id = g.show_id AND tvs.season_number = g.season_number \
               AND mi.episode_number = g.episode_number AND mi.missing_since IS NULL) \
         ) WHERE rn <= ",
    );
    slots_qb.push_bind(limit_per_show);
    let slot_rows: Vec<(ShowId, String)> = slots_qb
        .build_query_as()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    for (show_id, slot) in slot_rows {
        if let Some(entry) = details.get_mut(&show_id) {
            entry.1.push(slot);
        }
    }
    Ok(details)
}

/// Capped local paths and provider slots for ONE show's episode gaps.
pub async fn episode_gap_details(
    pool: &SqlitePool,
    show_id: &ShowId,
    limit: i64,
) -> Result<(Vec<String>, Vec<String>), ModelError> {
    let mut details =
        episode_gap_details_for_shows(pool, std::slice::from_ref(show_id), limit).await?;
    Ok(details.remove(show_id).unwrap_or_default())
}
