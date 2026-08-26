use super::model::TvShow;
use crate::domain::{LibraryId, ShowId};
use crate::models::error::ModelError;
use crate::models::media_item::push_show_library_filter;
use crate::models::media_metadata::push_content_rating_filter_on;
use crate::parental::ContentRestriction;
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WritePriority};
use sqlx::SqlitePool;

/// Find all TV shows across every library, ordered by title.
pub async fn find_all(pool: &SqlitePool) -> Result<Vec<TvShow>, ModelError> {
    sqlx::query_as::<_, TvShow>(
        "SELECT id, library_id, title, provider_id, provider, \
             poster_url, backdrop_url, overview, year, content_rating, status, original_language, original_country, original_network, first_aired, last_aired, next_aired, average_runtime, score, created_at, updated_at \
             FROM tv_shows ORDER BY title",
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find all TV shows across every library, ordered by title, capped at
/// `limit` rows — the related-shows row never transfers the whole show table.
pub async fn find_all_limited(pool: &SqlitePool, limit: i64) -> Result<Vec<TvShow>, ModelError> {
    sqlx::query_as::<_, TvShow>(
        "SELECT id, library_id, title, provider_id, provider, \
             poster_url, backdrop_url, overview, year, content_rating, status, original_language, original_country, original_network, first_aired, last_aired, next_aired, average_runtime, score, created_at, updated_at \
             FROM tv_shows ORDER BY title LIMIT ?1",
    )
    .bind(limit)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find a TV show by its id.
pub async fn find_by_id(pool: &SqlitePool, id: ShowId) -> Result<TvShow, ModelError> {
    sqlx::query_as::<_, TvShow>(
        "SELECT id, library_id, title, provider_id, provider, \
             poster_url, backdrop_url, overview, year, content_rating, status, original_language, original_country, original_network, first_aired, last_aired, next_aired, average_runtime, score, created_at, updated_at \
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
             poster_url, backdrop_url, overview, year, content_rating, status, original_language, original_country, original_network, first_aired, last_aired, next_aired, average_runtime, score, created_at, updated_at \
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
             poster_url, backdrop_url, overview, year, content_rating, status, original_language, original_country, original_network, first_aired, last_aired, next_aired, average_runtime, score, created_at, updated_at \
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
             poster_url, backdrop_url, overview, year, content_rating, status, original_language, original_country, original_network, first_aired, last_aired, next_aired, average_runtime, score, \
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

/// Count TV shows matching a search query — the show's own title, or any of
/// its episodes' titles/cast/crew names. Mirrors the show branch of
/// [`crate::models::media_item::search_matches`], including the
/// content-rating restriction on `ts.content_rating`, so the total matches
/// the restricted list the union paginates.
///
/// The WHERE clause must stay identical to the shows branch of
/// `media_item::search_matches` — this count drives its pagination.
/// `allowed` restricts to the viewer's granted libraries (MAR-033).
pub async fn count_search_shows(
    pool: &SqlitePool,
    query: &str,
    restriction: Option<&ContentRestriction>,
    allowed: Option<&[LibraryId]>,
) -> Result<i64, ModelError> {
    let mut builder = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
        "SELECT COUNT(*) FROM tv_shows ts WHERE (ts.title LIKE '%' || ",
    );
    builder.push_bind(query);
    builder.push(
        " || '%' OR EXISTS (SELECT 1 FROM tv_seasons tvs \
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

    let row: (i64,) = builder
        .build_query_as()
        .fetch_one(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.0)
}

/// Find TV shows belonging to a library, paginated and sorted.
///
/// `restriction` excludes shows whose content rating exceeds the user's
/// maximum, mirroring the flat-item listing so a restricted user sees the
/// same set on `kind:"tv"` library browse as on any other surface.
pub async fn find_by_library_id_paginated(
    pool: &SqlitePool,
    library_id: LibraryId,
    sort: crate::models::media_item::LibraryItemSort,
    offset: i64,
    limit: i64,
    restriction: Option<&ContentRestriction>,
) -> Result<(Vec<TvShow>, i64), ModelError> {
    // The restriction predicate is appended identically (on
    // `ts.content_rating`) across the rows query and the count, so the total
    // matches the restricted list. All binds go through `push_bind` in the
    // order they appear — no hardcoded `?N` to collide with numbered binds.
    let select = "SELECT id, library_id, title, provider_id, provider, \
             poster_url, backdrop_url, overview, year, content_rating, status, original_language, original_country, original_network, first_aired, last_aired, next_aired, average_runtime, score, created_at, updated_at \
             FROM tv_shows ts WHERE library_id = ";
    let order = match sort {
        crate::models::media_item::LibraryItemSort::Added => "ORDER BY created_at DESC, id DESC",
        crate::models::media_item::LibraryItemSort::Year => "ORDER BY year DESC NULLS LAST, id",
        _ => "ORDER BY title ASC NULLS LAST, id", // Title (default) or Path
    };

    let mut builder = sqlx::QueryBuilder::<sqlx::Sqlite>::new(select);
    builder.push_bind(&library_id);
    push_content_rating_filter_on(&mut builder, restriction, "ts.content_rating");
    builder.push(" ");
    builder.push(order);
    builder.push(" LIMIT ");
    builder.push_bind(limit);
    builder.push(" OFFSET ");
    builder.push_bind(offset);

    let rows: Vec<TvShow> = builder
        .build_query_as::<TvShow>()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    let mut count_builder = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
        "SELECT COUNT(*) FROM tv_shows ts WHERE library_id = ",
    );
    count_builder.push_bind(&library_id);
    push_content_rating_filter_on(&mut count_builder, restriction, "ts.content_rating");
    let total: (i64,) = count_builder
        .build_query_as()
        .fetch_one(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok((rows, total.0))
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
             s.poster_url, s.backdrop_url, s.overview, s.year, s.content_rating, s.status, s.original_language, s.original_country, s.original_network, s.first_aired, s.last_aired, s.next_aired, s.average_runtime, s.score, \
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
             s.poster_url, s.backdrop_url, s.overview, s.year, s.content_rating, s.status, s.original_language, s.original_country, s.original_network, s.first_aired, s.last_aired, s.next_aired, s.average_runtime, s.score, \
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
    Ok(())
}

/// A health-check row for a TV show: the show id and its title.
#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
pub struct ShowHealthItem {
    pub id: ShowId,
    pub title: String,
}

/// Shows that are missing enrichment — the health page's shows bucket. A show
/// counts as missing enrichment when any part of its metadata is incomplete:
/// the show has no poster, any of its seasons lacks a `name`, or any present
/// episode has no metadata row / a bare fallback / a review flag. TV shows roll
/// up their seasons and episodes so the admin manages enrichment at the show
/// level. Season completeness is deliberately `name`-only: providers routinely
/// omit per-season posters, so requiring one would leave a show permanently in
/// this bucket with no way to clear it via the Enrich flow. Ordered newest
/// first, capped like the other buckets.
pub async fn find_missing_metadata(
    pool: &SqlitePool,
    limit: i64,
) -> Result<Vec<ShowHealthItem>, ModelError> {
    sqlx::query_as::<_, ShowHealthItem>(
        "SELECT s.id AS id, s.title AS title \
         FROM tv_shows s \
         WHERE s.poster_url IS NULL \
            OR EXISTS (SELECT 1 FROM tv_seasons tvs \
                       WHERE tvs.show_id = s.id AND tvs.name IS NULL) \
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
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Count shows missing enrichment (same predicate as
/// [`find_missing_metadata`](Self::find_missing_metadata)).
pub async fn count_missing_metadata(pool: &SqlitePool) -> Result<i64, ModelError> {
    let row: (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM tv_shows s \
         WHERE s.poster_url IS NULL \
            OR EXISTS (SELECT 1 FROM tv_seasons tvs \
                       WHERE tvs.show_id = s.id AND tvs.name IS NULL) \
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
    sqlx::query_as::<_, ShowHealthItem>(
        "SELECT s.id AS id, s.title AS title \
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
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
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
    sqlx::query_as::<_, ShowHealthItem>(
        "SELECT s.id AS id, s.title AS title \
         FROM tv_shows s \
         WHERE EXISTS (SELECT 1 FROM tv_seasons tvs \
                       JOIN media_items mi ON mi.season_id = tvs.id \
                       JOIN media_metadata mm ON mm.media_item_id = mi.id \
                       WHERE tvs.show_id = s.id AND mm.provider = 'fallback') \
         ORDER BY s.updated_at DESC LIMIT ?1",
    )
    .bind(limit)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Count shows with at least one episode carrying a fallback row (same predicate
/// as [`find_fallback_shows`](Self::find_fallback_shows)).
pub async fn count_fallback_shows(pool: &SqlitePool) -> Result<i64, ModelError> {
    let row: (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM tv_shows s \
         WHERE EXISTS (SELECT 1 FROM tv_seasons tvs \
                       JOIN media_items mi ON mi.season_id = tvs.id \
                       JOIN media_metadata mm ON mm.media_item_id = mi.id \
                       WHERE tvs.show_id = s.id AND mm.provider = 'fallback')",
    )
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.0)
}
