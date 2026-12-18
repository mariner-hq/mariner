use super::model::{EpisodeGapShow, TvShow};
use crate::models::error::ModelError;
use crate::models::media_item::{push_metadata_present_show, push_show_library_filter};
use crate::models::media_metadata::push_content_rating_filter_on;
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WritePriority};
use crate::{LibraryId, ShowId};
use mariner_types::ContentRestriction;
use sqlx::SqlitePool;

/// All presentable shows across every library, ordered by title. Shows without
/// usable metadata or a presentable episode are hidden.
pub async fn find_all(pool: &SqlitePool) -> Result<Vec<TvShow>, ModelError> {
    let mut builder = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
        "SELECT id, library_id, title, provider_id, provider, \
             poster_url, backdrop_url, overview, year, content_rating, status, original_language, original_country, original_network, first_aired, last_aired, next_aired, average_runtime, score, mariner_score, mariner_popularity, created_at, updated_at \
             FROM tv_shows ts WHERE 1 = 1",
    );
    push_metadata_present_show(&mut builder);
    builder.push(" ORDER BY ts.title");
    builder
        .build_query_as::<TvShow>()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Presentable shows, ordered by title and capped at `limit` — the related-shows
/// row never transfers the whole show table.
pub async fn find_all_limited(pool: &SqlitePool, limit: i64) -> Result<Vec<TvShow>, ModelError> {
    let mut builder = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
        "SELECT id, library_id, title, provider_id, provider, \
             poster_url, backdrop_url, overview, year, content_rating, status, original_language, original_country, original_network, first_aired, last_aired, next_aired, average_runtime, score, mariner_score, mariner_popularity, created_at, updated_at \
             FROM tv_shows ts WHERE 1 = 1",
    );
    push_metadata_present_show(&mut builder);
    builder.push(" ORDER BY ts.title LIMIT ");
    builder.push_bind(limit);
    builder
        .build_query_as::<TvShow>()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

pub async fn find_by_id(pool: &SqlitePool, id: ShowId) -> Result<TvShow, ModelError> {
    sqlx::query_as::<_, TvShow>(
        "SELECT id, library_id, title, provider_id, provider, \
             poster_url, backdrop_url, overview, year, content_rating, status, original_language, original_country, original_network, first_aired, last_aired, next_aired, average_runtime, score, mariner_score, mariner_popularity, created_at, updated_at \
             FROM tv_shows WHERE id = ?1",
    )
    .bind(&id)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?
    .ok_or_else(|| ModelError::TvShowNotFound(id.to_string()))
}

pub async fn find_by_library_id(
    pool: &SqlitePool,
    library_id: LibraryId,
) -> Result<Vec<TvShow>, ModelError> {
    sqlx::query_as::<_, TvShow>(
        "SELECT id, library_id, title, provider_id, provider, \
             poster_url, backdrop_url, overview, year, content_rating, status, original_language, original_country, original_network, first_aired, last_aired, next_aired, average_runtime, score, mariner_score, mariner_popularity, created_at, updated_at \
             FROM tv_shows WHERE library_id = ?1 ORDER BY title",
    )
    .bind(library_id)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find a TV show by title and library, returning `None` if no match.
///
/// Both write and lookup normalize with the shared Rust `normalize_name` and
/// compare `title_key`, so non-ASCII casing matches identically everywhere.
pub async fn find_by_title_and_library(
    executor: impl sqlx::Executor<'_, Database = sqlx::Sqlite>,
    title: &str,
    library_id: LibraryId,
) -> Result<Option<TvShow>, ModelError> {
    let title_key = mariner_types::normalize_name(title);
    sqlx::query_as::<_, TvShow>(
        "SELECT id, library_id, title, provider_id, provider, \
             poster_url, backdrop_url, overview, year, content_rating, status, original_language, original_country, original_network, first_aired, last_aired, next_aired, average_runtime, score, mariner_score, mariner_popularity, created_at, updated_at \
             FROM tv_shows WHERE title_key = ?1 AND library_id = ?2",
    )
    .bind(title_key)
    .bind(library_id)
    .fetch_optional(executor)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Load shows by id in no particular order; empty `ids` skips the query. Used by
/// the search service to hydrate the union-ordered id list.
pub async fn find_by_ids(pool: &SqlitePool, ids: &[ShowId]) -> Result<Vec<TvShow>, ModelError> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }

    let mut builder = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
        "SELECT id, library_id, title, provider_id, provider, \
             poster_url, backdrop_url, overview, year, content_rating, status, original_language, original_country, original_network, first_aired, last_aired, next_aired, average_runtime, score, mariner_score, mariner_popularity, \
             created_at, updated_at \
             FROM tv_shows WHERE id IN (",
    );
    let mut separated = builder.separated(", ");
    for id in ids {
        separated.push_bind(id.clone());
    }
    separated.push_unseparated(")");

    builder
        .build_query_as::<TvShow>()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

pub async fn count(pool: &SqlitePool) -> Result<i64, ModelError> {
    let row: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM tv_shows")
        .fetch_one(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.0)
}

/// The subset of `ids` that are presentable (show-level metadata, or at least one
/// presentable episode) — used to filter a listing whose query is shared with
/// non-listing callers.
pub async fn presentable_show_ids(
    pool: &SqlitePool,
    ids: &[ShowId],
) -> Result<std::collections::HashSet<ShowId>, ModelError> {
    if ids.is_empty() {
        return Ok(std::collections::HashSet::new());
    }
    let mut builder =
        sqlx::QueryBuilder::<sqlx::Sqlite>::new("SELECT ts.id FROM tv_shows ts WHERE ts.id IN (");
    let mut separated = builder.separated(", ");
    for id in ids {
        separated.push_bind(id.clone());
    }
    separated.push_unseparated(")");
    push_metadata_present_show(&mut builder);
    let rows: Vec<(ShowId,)> = builder
        .build_query_as()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(rows.into_iter().map(|(id,)| id).collect())
}

/// Whether any present episode is flagged `needs_review` — drives the
/// best-effort-match badge on the show-detail page.
pub async fn needs_review(pool: &SqlitePool, show_id: ShowId) -> Result<bool, ModelError> {
    let row: (i64,) = sqlx::query_as(
        "SELECT EXISTS (\
           SELECT 1 FROM tv_seasons tvs \
           JOIN media_items mi ON mi.season_id = tvs.id \
           JOIN media_metadata mm ON mm.media_item_id = mi.id \
           WHERE tvs.show_id = ?1 AND mi.missing_since IS NULL AND mm.needs_review = 1\
         )",
    )
    .bind(show_id)
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.0 != 0)
}

/// Count shows matching a search query — the show's own title or any episode's
/// title/cast/crew. Its WHERE clause must stay identical to the shows branch of
/// `media_item::search_matches`, which drives that list's pagination, including
/// the `ts.content_rating` restriction.
pub async fn count_search_shows(
    pool: &SqlitePool,
    query: &str,
    restriction: Option<&ContentRestriction>,
    allowed: Option<&[LibraryId]>,
) -> Result<i64, ModelError> {
    let Some(match_query) = crate::models::media_item::fts_query(query) else {
        return Ok(0);
    };
    let normalized_query = mariner_types::normalize_name(query);
    let mut builder = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
        "SELECT COUNT(*) FROM tv_shows ts WHERE ((ts.id IN \
             (SELECT entity_id FROM search_index WHERE entity_type = 'show' AND search_index MATCH ",
    );
    builder.push_bind(match_query);
    builder.push(
        ")) OR EXISTS (SELECT 1 FROM tv_seasons tvs \
              JOIN media_items mi ON mi.season_id = tvs.id \
              JOIN media_metadata mm ON mm.media_item_id = mi.id \
              WHERE tvs.show_id = ts.id AND mm.title LIKE '%' || ",
    );
    builder.push_bind(query);
    builder.push(
        " || '%') OR EXISTS (SELECT 1 FROM tv_seasons tvs \
              JOIN media_items mi ON mi.season_id = tvs.id \
              JOIN media_item_cast mic ON mic.media_item_id = mi.id \
              JOIN people p ON p.id = mic.person_id \
              WHERE tvs.show_id = ts.id AND p.name LIKE '%' || ",
    );
    builder.push_bind(query);
    builder.push(
        " || '%') OR EXISTS (SELECT 1 FROM tv_seasons tvs \
              JOIN media_items mi ON mi.season_id = tvs.id \
              JOIN media_item_crew micr ON micr.media_item_id = mi.id \
              JOIN people p ON p.id = micr.person_id \
              WHERE tvs.show_id = ts.id AND p.name LIKE '%' || ",
    );
    builder.push_bind(query);
    builder.push(
        " || '%') OR EXISTS (SELECT 1 FROM alternate_titles at \
              WHERE at.entity_type = 'show' AND at.entity_id = ts.id \
                AND instr(at.normalized_title, ",
    );
    builder.push_bind(normalized_query.clone());
    builder.push(
        ") > 0) OR EXISTS (SELECT 1 FROM metadata_translations mt \
              WHERE mt.entity_type = 'show' AND mt.entity_id = ts.id \
                AND mt.field IN ('title', 'overview') AND instr(mt.normalized_value, ",
    );
    builder.push_bind(normalized_query.clone());
    builder.push(") > 0))");
    push_show_library_filter(&mut builder, allowed);
    push_content_rating_filter_on(&mut builder, restriction, "ts.content_rating");
    push_metadata_present_show(&mut builder);

    let row: (i64,) = builder
        .build_query_as()
        .fetch_one(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.0)
}

/// Shows in a library whose metadata is incomplete: no poster, a season with a
/// NULL name (new since the last enrich), or a present episode with no metadata
/// row / a bare fallback.
pub async fn find_shows_needing_enrichment(
    pool: &SqlitePool,
    library_id: LibraryId,
) -> Result<Vec<TvShow>, ModelError> {
    sqlx::query_as::<_, TvShow>(
        "SELECT DISTINCT s.id, s.library_id, s.title, s.provider_id, s.provider, \
             s.poster_url, s.backdrop_url, s.overview, s.year, s.content_rating, s.status, s.original_language, s.original_country, s.original_network, s.first_aired, s.last_aired, s.next_aired, s.average_runtime, s.score, s.mariner_score, s.mariner_popularity, \
             s.created_at, s.updated_at \
             FROM tv_shows s \
             WHERE s.library_id = ?1 \
               AND (s.poster_url IS NULL \
                    OR EXISTS (SELECT 1 FROM tv_seasons \
                               WHERE show_id = s.id AND name IS NULL) \
                    OR EXISTS (SELECT 1 FROM tv_seasons ts2 \
                               JOIN media_items mi2 ON mi2.season_id = ts2.id \
                               LEFT JOIN media_metadata mm2 ON mm2.media_item_id = mi2.id \
                               WHERE ts2.show_id = s.id \
                                 AND mi2.library_id = s.library_id \
                                 AND mi2.missing_since IS NULL \
                                 AND (mm2.media_item_id IS NULL \
                                      OR mm2.provider = 'fallback')))",
    )
    .bind(library_id)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Shows needing enrichment that have genuinely new work since `since` (a scan
/// start). The bound is deliberately split per table: adding a season inserts a
/// `tv_seasons` row without touching `tv_shows.updated_at`, so a single
/// show-level bound would miss exactly the new-season case this exists for.
///
/// Permanent poster failures are not replayed on unchanged rescans; new seasons
/// on existing shows are.
pub async fn find_shows_needing_enrichment_since(
    pool: &SqlitePool,
    library_id: LibraryId,
    since: i64,
) -> Result<Vec<TvShow>, ModelError> {
    sqlx::query_as::<_, TvShow>(
        "SELECT DISTINCT s.id, s.library_id, s.title, s.provider_id, s.provider, \
             s.poster_url, s.backdrop_url, s.overview, s.year, s.content_rating, s.status, s.original_language, s.original_country, s.original_network, s.first_aired, s.last_aired, s.next_aired, s.average_runtime, s.score, s.mariner_score, s.mariner_popularity, \
             s.created_at, s.updated_at \
             FROM tv_shows s \
             WHERE s.library_id = ?1 \
               AND (\
                    (s.poster_url IS NULL AND s.updated_at >= ?2) \
                    OR EXISTS (SELECT 1 FROM tv_seasons ts \
                               WHERE ts.show_id = s.id \
                                 AND ts.name IS NULL \
                                 AND ts.updated_at >= ?2) \
                    OR EXISTS (SELECT 1 FROM tv_seasons ts2 \
                               JOIN media_items mi2 ON mi2.season_id = ts2.id \
                               LEFT JOIN media_metadata mm2 ON mm2.media_item_id = mi2.id \
                               WHERE ts2.show_id = s.id \
                                 AND mi2.library_id = s.library_id \
                                 AND mi2.missing_since IS NULL \
                                 AND (mm2.media_item_id IS NULL \
                                      OR mm2.provider = 'fallback') \
                                 AND (mi2.created_at >= ?2 OR mi2.updated_at >= ?2)) \
               )",
    )
    .bind(library_id)
    .bind(since)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Delete a show by id. Returns `DatabaseError` if a foreign key blocks it (e.g.
/// the show still has seasons — `ON DELETE RESTRICT`).
// Used by the mariner crate's tests via the test-utils feature.
#[cfg_attr(not(feature = "test-utils"), allow(dead_code))]
pub async fn delete(write_actor: &WriteActorHandle, id: ShowId) -> Result<(), ModelError> {
    // `tv_show_trailers.show_id` is FK-RESTRICT, so clear trailers before removing
    // the show (mirrors the media-item trailer cleanup).
    write_actor
        .delete(
            WritePriority::High,
            TableName::TvShowTrailers,
            vec!["show_id"],
            vec![SqlValue::text(id.to_string())],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    write_actor
        .delete(
            WritePriority::High,
            TableName::TvShows,
            vec!["id"],
            vec![SqlValue::text(id.to_string())],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    crate::models::provider_id::delete_for_entity(
        write_actor,
        crate::models::provider_id::ProviderIdEntity::Show,
        &crate::models::provider_id::show_ref(&id),
    )
    .await?;
    crate::models::provider_score::delete_for_entity(
        write_actor,
        crate::models::provider_score::ScoreEntity::Show,
        &crate::models::provider_id::show_ref(&id),
    )
    .await?;
    crate::models::metadata_refresh_state::delete_for_entity(
        write_actor,
        crate::models::metadata_refresh_state::RefreshEntityType::Show,
        &crate::models::metadata_refresh_state::show_ref(&id),
    )
    .await?;
    Ok(())
}

pub(crate) fn push_unmatched_shows(qb: &mut sqlx::QueryBuilder<sqlx::Sqlite>) {
    qb.push(
        " FROM tv_shows ts JOIN libraries l ON l.id = ts.library_id \
             WHERE l.type = 'tv' AND ",
    )
    .push(crate::models::media_item::UNMATCHED_SHOW);
    push_metadata_present_show(qb);
}

pub async fn unmatched_shows(pool: &SqlitePool) -> Result<(i64, Vec<ShowHealthItem>), ModelError> {
    let mut qb = sqlx::QueryBuilder::new("SELECT COUNT(*) OVER () AS total, ts.id, ts.title");
    push_unmatched_shows(&mut qb);
    qb.push(" ORDER BY ts.updated_at DESC, ts.id LIMIT 50");
    crate::models::media_item::health_sample(pool, qb).await
}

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
    let mut rows = sqlx::query_as::<_, ShowHealthItem>(
        "SELECT s.id AS id, s.title AS title, \
                (s.poster_url IS NULL) AS missing_poster, \
                (SELECT COUNT(*) FROM tv_seasons tvs \
                   JOIN media_items mi ON mi.season_id = tvs.id \
                   LEFT JOIN media_metadata mm ON mm.media_item_id = mi.id \
                  WHERE tvs.show_id = s.id \
                    AND mi.missing_since IS NULL \
                    AND (mm.media_item_id IS NULL \
                         OR mm.provider = 'fallback' \
                         OR mm.needs_review = 1)) AS incomplete_episodes \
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
    )
    .bind(limit)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    for row in &mut rows {
        row.fold_missing_reason();
    }
    Ok(rows)
}

/// Count shows missing enrichment (same predicate as [`find_missing_metadata`]).
pub async fn count_missing_metadata(pool: &SqlitePool) -> Result<i64, ModelError> {
    let row: (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM tv_shows s \
         WHERE s.poster_url IS NULL \
            OR EXISTS (SELECT 1 FROM tv_seasons tvs \
                       JOIN media_items mi ON mi.season_id = tvs.id \
                       LEFT JOIN media_metadata mm ON mm.media_item_id = mi.id \
                       WHERE tvs.show_id = s.id \
                         AND mi.missing_since IS NULL \
                         AND (mm.media_item_id IS NULL \
                              OR mm.provider = 'fallback' \
                              OR mm.needs_review = 1))",
    )
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.0)
}

/// Shows with at least one episode flagged `needs_review` — episodes roll up so the
/// admin reviews the show once. Show metadata has no `needs_review` of its own, so
/// the predicate keys off episode metadata rows.
pub async fn find_needs_review_shows(
    pool: &SqlitePool,
    limit: i64,
) -> Result<Vec<ShowHealthItem>, ModelError> {
    let mut rows = sqlx::query_as::<_, ShowHealthItem>(
        "SELECT s.id AS id, s.title AS title, \
                (SELECT COUNT(*) FROM tv_seasons tvs \
                   JOIN media_items mi ON mi.season_id = tvs.id \
                   JOIN media_metadata mm ON mm.media_item_id = mi.id \
                  WHERE tvs.show_id = s.id AND mm.needs_review = 1) AS flagged_episodes \
         FROM tv_shows s \
         WHERE EXISTS (SELECT 1 FROM tv_seasons tvs \
                       JOIN media_items mi ON mi.season_id = tvs.id \
                       JOIN media_metadata mm ON mm.media_item_id = mi.id \
                       WHERE tvs.show_id = s.id AND mm.needs_review = 1) \
         ORDER BY s.updated_at DESC LIMIT ?1",
    )
    .bind(limit)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    for row in &mut rows {
        row.fold_flagged_reason("flagged for review");
    }
    Ok(rows)
}

/// Count shows with at least one episode flagged `needs_review` (same predicate
/// as [`find_needs_review_shows`](Self::find_needs_review_shows)).
pub async fn count_needs_review_shows(pool: &SqlitePool) -> Result<i64, ModelError> {
    let row: (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM tv_shows s \
         WHERE EXISTS (SELECT 1 FROM tv_seasons tvs \
                       JOIN media_items mi ON mi.season_id = tvs.id \
                       JOIN media_metadata mm ON mm.media_item_id = mi.id \
                       WHERE tvs.show_id = s.id AND mm.needs_review = 1)",
    )
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.0)
}

/// Shows with at least one episode stuck on a filename-title fallback row; episodes
/// roll up so the admin re-matches the whole show once.
pub async fn find_fallback_shows(
    pool: &SqlitePool,
    limit: i64,
) -> Result<Vec<ShowHealthItem>, ModelError> {
    let mut rows = sqlx::query_as::<_, ShowHealthItem>(
        "SELECT s.id AS id, s.title AS title, \
                (SELECT COUNT(*) FROM tv_seasons tvs \
                   JOIN media_items mi ON mi.season_id = tvs.id \
                   JOIN media_metadata mm ON mm.media_item_id = mi.id \
                  WHERE tvs.show_id = s.id AND mm.provider = 'fallback' AND mm.needs_review = 0) AS flagged_episodes \
         FROM tv_shows s \
         WHERE EXISTS (SELECT 1 FROM tv_seasons tvs \
                       JOIN media_items mi ON mi.season_id = tvs.id \
                       JOIN media_metadata mm ON mm.media_item_id = mi.id \
                       WHERE tvs.show_id = s.id AND mm.provider = 'fallback' AND mm.needs_review = 0) \
         ORDER BY s.updated_at DESC LIMIT ?1",
    )
    .bind(limit)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    for row in &mut rows {
        row.fold_flagged_reason("on filename fallback");
    }
    Ok(rows)
}

/// Count shows with at least one episode carrying a fallback row (same predicate
/// as [`find_fallback_shows`](Self::find_fallback_shows)).
pub async fn count_fallback_shows(pool: &SqlitePool) -> Result<i64, ModelError> {
    let row: (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM tv_shows s \
         WHERE EXISTS (SELECT 1 FROM tv_seasons tvs \
                       JOIN media_items mi ON mi.season_id = tvs.id \
                       JOIN media_metadata mm ON mm.media_item_id = mi.id \
                       WHERE tvs.show_id = s.id AND mm.provider = 'fallback' AND mm.needs_review = 0)",
    )
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.0)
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
    let mut rows = sqlx::query_as::<_, ShowHealthItem>(
        "SELECT s.id AS id, s.title AS title, \
                (s.poster_url IS NULL) AS missing_poster, \
                (SELECT COUNT(*) FROM tv_seasons tvs \
                   JOIN media_items mi ON mi.season_id = tvs.id \
                   LEFT JOIN media_metadata mm ON mm.media_item_id = mi.id \
                  WHERE tvs.show_id = s.id \
                    AND mi.missing_since IS NULL \
                    AND (mm.media_item_id IS NULL \
                         OR mm.provider = 'fallback' \
                         OR mm.needs_review = 1)) AS incomplete_episodes, \
                (SELECT COUNT(*) FROM tv_seasons tvs \
                   JOIN media_items mi ON mi.season_id = tvs.id \
                   JOIN media_metadata mm ON mm.media_item_id = mi.id \
                  WHERE tvs.show_id = s.id AND mm.needs_review = 1) AS flagged_episodes, \
                (SELECT COUNT(*) FROM tv_seasons tvs \
                   JOIN media_items mi ON mi.season_id = tvs.id \
                   JOIN media_metadata mm ON mm.media_item_id = mi.id \
                  WHERE tvs.show_id = s.id AND mm.provider = 'fallback' AND mm.needs_review = 0) AS fallback_episodes \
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
    )
    .bind(limit)
    .bind(offset)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    for row in &mut rows {
        row.fold_unified_reason();
    }
    Ok(rows)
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

    let rows = sqlx::query_as::<_, RowWithTotal>(
        "SELECT COUNT(*) OVER () AS total, id, title, unmatched_local, provider_only, special_gaps \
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
    )
    .bind(limit)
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

/// Every show's id + title — the extras roll-up's folder→show matcher, so a large
/// show table costs one cheap scan.
pub async fn find_title_map(pool: &SqlitePool) -> Result<Vec<(ShowId, String)>, ModelError> {
    sqlx::query_as::<_, (ShowId, String)>("SELECT id, title FROM tv_shows ORDER BY title")
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Remaining metadata gaps for ONE show — what the metadata-apply endpoint reports
/// after a manual apply, so the admin learns what the show still needs instead of
/// a bare 204. Same predicates as the missing-metadata health bucket.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ShowMetadataGaps {
    pub missing_poster: bool,
    /// Present episodes still without real metadata.
    pub incomplete_episodes: i64,
    /// Those episodes' paths (capped by the caller's `path_limit`) — the actionable
    /// list the admin resolves next.
    pub incomplete_episode_paths: Vec<String>,
}

/// Compute [`ShowMetadataGaps`] for one show; returns zeroed gaps when the show
/// does not exist.
pub async fn show_metadata_gaps(
    pool: &SqlitePool,
    show_id: &ShowId,
    path_limit: i64,
) -> Result<ShowMetadataGaps, ModelError> {
    let (poster_missing, incomplete): (i64, i64) = sqlx::query_as(
        "SELECT COALESCE((SELECT (s.poster_url IS NULL) FROM tv_shows s WHERE s.id = ?1), 0), \
                (SELECT COUNT(*) FROM tv_seasons tvs \
                   JOIN media_items mi ON mi.season_id = tvs.id \
                   LEFT JOIN media_metadata mm ON mm.media_item_id = mi.id \
                  WHERE tvs.show_id = ?1 \
                    AND mi.missing_since IS NULL \
                    AND (mm.media_item_id IS NULL \
                         OR mm.provider = 'fallback' \
                         OR mm.needs_review = 1))",
    )
    .bind(show_id)
    .bind(show_id)
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    let paths: Vec<String> = sqlx::query_scalar(
        "SELECT mi.path FROM tv_seasons tvs \
           JOIN media_items mi ON mi.season_id = tvs.id \
           LEFT JOIN media_metadata mm ON mm.media_item_id = mi.id \
          WHERE tvs.show_id = ?1 \
            AND mi.missing_since IS NULL \
            AND (mm.media_item_id IS NULL \
                 OR mm.provider = 'fallback' \
                 OR mm.needs_review = 1) \
          ORDER BY mi.path LIMIT ?2",
    )
    .bind(show_id)
    .bind(path_limit)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(ShowMetadataGaps {
        missing_poster: poster_missing != 0,
        incomplete_episodes: incomplete,
        incomplete_episode_paths: paths,
    })
}
