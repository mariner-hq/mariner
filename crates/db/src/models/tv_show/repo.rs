use super::model::TvShow;
use crate::models::error::ModelError;
use crate::models::media_item::{push_metadata_present_show, push_show_library_filter};
use crate::models::media_metadata::push_content_rating_filter_on;
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WritePriority};
use crate::{LibraryId, ShowId};
use mariner_types::ContentRestriction;
use sqlx::SqlitePool;

/// Find all TV shows across every library, ordered by title. Only presentable
/// shows are returned — shows without usable metadata or a
/// presentable episode are hidden from the user-facing listing.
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

/// Find all TV shows across every library, ordered by title, capped at
/// `limit` rows — the related-shows row never transfers the whole show table.
/// Only presentable shows are returned.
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

/// Find a TV show by its id.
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

/// Find all TV shows belonging to a library.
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

/// Find a TV show by title (case-insensitive) and library, returning `None` if no match.
pub async fn find_by_title_and_library(
    executor: impl sqlx::Executor<'_, Database = sqlx::Sqlite>,
    title: &str,
    library_id: LibraryId,
) -> Result<Option<TvShow>, ModelError> {
    sqlx::query_as::<_, TvShow>(
        "SELECT id, library_id, title, provider_id, provider, \
             poster_url, backdrop_url, overview, year, content_rating, status, original_language, original_country, original_network, first_aired, last_aired, next_aired, average_runtime, score, mariner_score, mariner_popularity, created_at, updated_at \
             FROM tv_shows WHERE LOWER(title) = LOWER(?1) AND library_id = ?2",
    )
    .bind(title)
    .bind(library_id)
    .fetch_optional(executor)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Load TV shows by their ids, preserving no particular order.
///
/// Returns an empty `Vec` when `ids` is empty — no query is executed. Used by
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

/// Count every TV show across all libraries (admin system counts).
pub async fn count(pool: &SqlitePool) -> Result<i64, ModelError> {
    let row: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM tv_shows")
        .fetch_one(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.0)
}

/// The subset of `ids` that are presentable (show-level provider
/// metadata, or at least one presentable episode). Used to filter the
/// user-facing shows listing where the underlying query is shared with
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

/// Whether any present episode of the show carries a `needs_review` flag
///  — drives the best-effort-match badge on the show-detail page.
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

/// Count TV shows matching a search query — the show's own title, or any of
/// its episodes' titles/cast/crew names. Mirrors the show branch of
/// [`crate::models::media_item::search_matches`], including the
/// content-rating restriction on `ts.content_rating`, so the total matches
/// the restricted list the union paginates.
///
/// The WHERE clause must stay identical to the shows branch of
/// `media_item::search_matches` — this count drives its pagination.
/// `allowed` restricts to the viewer's granted libraries.
pub async fn count_search_shows(
    pool: &SqlitePool,
    query: &str,
    restriction: Option<&ContentRestriction>,
    allowed: Option<&[LibraryId]>,
) -> Result<i64, ModelError> {
    let Some(match_query) = crate::models::media_item::fts_query(query) else {
        return Ok(0);
    };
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
    builder.push(" || '%'))");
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

/// Find TV shows in a library whose metadata is missing — either the show
/// itself has no poster, any of its seasons have a NULL name (new seasons
/// added via re-scan that haven't been enriched yet), or any present episode
/// lacks a real metadata row (absent / bare `fallback` — a newly added or
/// previously-failed episode must not wait for a manual trigger).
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

/// Show-level counterpart of `find_enrichable_by_library_id_since`: shows that
/// need enrichment **and** have genuinely new work since `since` (a scan start
/// time).
///
/// The bound is deliberately **split**, not a single `s.updated_at` check:
/// adding a new season to an existing show inserts a `tv_seasons` row with
/// `updated_at = now` and does **not** touch `tv_shows.updated_at` (verified
/// against `execute_scaffold_tv_hierarchy`). A single show-level bound would
/// skip exactly the case this query exists for — "new seasons added via
/// re-scan that haven't been enriched yet" (the fn's own doc comment above).
///
/// - `s.poster_url IS NULL AND s.updated_at >= since` — a new show, or a
///   previously-failed show retried because it changed.
/// - `EXISTS (… ts.name IS NULL AND ts.updated_at >= since)` — a new season
///   added this scan.
/// - `EXISTS (… episode metadata missing AND mi2.updated_at >= since)` — a new
///   or changed episode added this scan whose file was never enriched.
///
/// Permanent poster failures are therefore not replayed on unchanged re-scans;
/// new seasons on existing shows are. See docs/plans/scan-pipeline-status.md
/// Step 7.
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

/// Delete a TV show by its id.
///
/// Returns `DatabaseError` if a foreign key constraint is triggered
/// (e.g. the show still has seasons — `ON DELETE RESTRICT`).
// Used by the mariner crate's tests via the test-utils feature.
#[cfg_attr(not(feature = "test-utils"), allow(dead_code))]
pub async fn delete(write_actor: &WriteActorHandle, id: ShowId) -> Result<(), ModelError> {
    // `tv_show_trailers.show_id` is FK-RESTRICT on tv_shows — clear trailers
    // before removing the show row (mirrors the media-item trailer cleanup).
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
    Ok(())
}

/// A health-check row for a TV show: the show id, its title, and why it's
/// flagged. The bucket-specific raw columns (`incomplete_episodes`,
/// `missing_poster`, `flagged_episodes`) are selected by whichever bucket
/// query produced the row (the others stay at their defaults) and folded into
/// the human-readable `reason` — the surface the API/web render.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct ShowHealthItem {
    pub id: ShowId,
    pub title: String,
    /// Short human-readable reason the show is in its health bucket — e.g.
    /// "missing poster", "3 episodes without metadata",
    /// "2 episodes flagged for review". Empty when no specific reason applies.
    #[sqlx(default)]
    pub reason: String,
    /// Present episodes with missing/fallback/needs-review metadata
    /// (missing-metadata bucket only).
    #[sqlx(default)]
    incomplete_episodes: i64,
    /// The show has no poster (missing-metadata bucket only).
    #[sqlx(default)]
    missing_poster: bool,
    /// Episodes flagged needs-review (needs-review bucket / unified query).
    #[sqlx(default)]
    flagged_episodes: i64,
    /// Episodes stuck on a filename-title fallback row (fallback bucket /
    /// unified query).
    #[sqlx(default)]
    fallback_episodes: i64,
    /// Standalone TV-library files (extras, unparseable) attributed to this
    /// show's folder — info badge, NOT a needs-review count. Set by the
    /// needs-review service from the extras roll-up; 0 when absent.
    #[sqlx(default)]
    pub unassigned_extras: i64,
}

impl ShowHealthItem {
    /// Fold the missing-metadata bucket's raw columns into `reason` — both
    /// poster and episode gaps can hold a show in this bucket, so the line
    /// carries whichever apply.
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

    /// Fold the needs-review / fallback buckets' `flagged_episodes` into
    /// `reason` with the given verb ("flagged for review" / "on filename
    /// fallback").
    fn fold_flagged_reason(&mut self, verb: &str) {
        if self.flagged_episodes > 0 {
            self.reason = format!(
                "{} episode{} {verb}",
                self.flagged_episodes,
                if self.flagged_episodes == 1 { "" } else { "s" }
            );
        }
    }

    /// Fold ALL of the unified needs-review bucket's raw columns into
    /// `reason` — missing poster, episodes without metadata, episodes flagged
    /// for review, and episodes on a filename fallback. Order: poster, then
    /// the overall incomplete count, then the two specific markers.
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

/// Shows that are missing enrichment — the health page's shows bucket. A show
/// counts as missing enrichment when any part of its metadata is incomplete:
/// the show has no poster, or any present episode has no metadata row / a bare
/// fallback / a review flag. TV shows roll up their seasons and episodes so
/// the admin manages enrichment at the show level. (Null season names are
/// deliberately tolerated — providers routinely omit them, and requiring one
/// would leave a show permanently in this bucket.) Ordered
/// newest first, capped like the other buckets.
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

/// Count shows missing enrichment (same predicate as
/// [`find_missing_metadata`](Self::find_missing_metadata)).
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

/// Shows with at least one episode flagged `needs_review` — the health page's
/// needs-review shows bucket. Episodes roll up into their show via the EXISTS
/// on `tv_seasons`/`media_items`, so the admin reviews the whole show once
/// rather than every flagged episode. Show metadata itself has a poster/overview
/// only (no `needs_review`), so the predicate keys off episode metadata rows.
/// Ordered newest first, capped like the other buckets.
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

/// Shows with at least one episode stuck with a filename-title fallback row
/// (`provider = 'fallback'`) — the health page's fallback shows bucket. Like
/// [`find_needs_review_shows`](Self::find_needs_review_shows), episodes roll up
/// into their show so the admin re-matches the whole show once. Ordered newest
/// first, capped like the other buckets.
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

/// Shows in the UNIFIED needs-review bucket — the union of needs-review,
/// fallback, and missing-metadata — paginated, newest first. The union's
/// predicate collapses to the missing-metadata predicate (a needs-review or
/// fallback episode row is by definition an "episode without real metadata"),
/// so a show is in the bucket exactly when it has no poster or any present
/// episode lacks real metadata. Each row additionally carries the per-bucket
/// sub-counts so the reason line can distinguish "flagged for review" from
/// "on filename fallback" from "missing poster".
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

/// Every show's id + title — the extras roll-up's folder→show matcher. Only
/// these two columns, so a large show table costs one cheap scan.
pub async fn find_title_map(pool: &SqlitePool) -> Result<Vec<(ShowId, String)>, ModelError> {
    sqlx::query_as::<_, (ShowId, String)>("SELECT id, title FROM tv_shows ORDER BY title")
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Remaining metadata gaps for ONE show — what the metadata-apply endpoint
/// reports after a manual apply, so the admin learns what the show still
/// needs instead of a bare 204. Same predicates as the missing-metadata health
/// bucket: `missing_poster` (show-level) and the present episodes with no real
/// metadata (missing row / fallback / needs-review).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ShowMetadataGaps {
    pub missing_poster: bool,
    /// Present episodes still without real metadata.
    pub incomplete_episodes: i64,
    /// Those episodes' paths (capped by the caller's `path_limit`) — the
    /// actionable list the admin resolves next.
    pub incomplete_episode_paths: Vec<String>,
}

/// Compute [`ShowMetadataGaps`] for one show. Returns zeroed gaps when the
/// show doesn't exist (the caller treats a missing show as no remaining gaps;
/// the apply route already validated the id).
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
