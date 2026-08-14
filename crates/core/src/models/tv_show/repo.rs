use super::model::TvShow;
use crate::domain::{LibraryId, ShowId};
use crate::models::error::ModelError;
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WritePriority};
use sqlx::SqlitePool;

/// Find all TV shows across every library, ordered by title.
pub async fn find_all(pool: &SqlitePool) -> Result<Vec<TvShow>, ModelError> {
    sqlx::query_as::<_, TvShow>(
        "SELECT id, library_id, title, provider_id, provider, \
             poster_url, overview, year, content_rating, created_at, updated_at \
             FROM tv_shows ORDER BY title",
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find a TV show by its id.
pub async fn find_by_id(pool: &SqlitePool, id: ShowId) -> Result<TvShow, ModelError> {
    sqlx::query_as::<_, TvShow>(
        "SELECT id, library_id, title, provider_id, provider, \
             poster_url, overview, year, content_rating, created_at, updated_at \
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
             poster_url, overview, year, content_rating, created_at, updated_at \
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
             poster_url, overview, year, content_rating, created_at, updated_at \
             FROM tv_shows WHERE LOWER(title) = LOWER(?1) AND library_id = ?2",
    )
    .bind(title)
    .bind(library_id)
    .fetch_optional(executor)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find TV shows belonging to a library, paginated and sorted.
pub async fn find_by_library_id_paginated(
    pool: &SqlitePool,
    library_id: LibraryId,
    sort: crate::models::media_item::LibraryItemSort,
    offset: i64,
    limit: i64,
) -> Result<(Vec<TvShow>, i64), ModelError> {
    let rows = match sort {
        crate::models::media_item::LibraryItemSort::Added => {
            sqlx::query_as::<_, TvShow>(
                "SELECT id, library_id, title, provider_id, provider, \
                     poster_url, overview, year, content_rating, \
                     created_at, updated_at \
                     FROM tv_shows WHERE library_id = ?1 \
                     ORDER BY created_at DESC, id DESC \
                     LIMIT ?2 OFFSET ?3",
            )
            .bind(&library_id)
            .bind(limit)
            .bind(offset)
            .fetch_all(pool)
            .await
        }
        crate::models::media_item::LibraryItemSort::Year => {
            sqlx::query_as::<_, TvShow>(
                "SELECT id, library_id, title, provider_id, provider, \
                     poster_url, overview, year, content_rating, \
                     created_at, updated_at \
                     FROM tv_shows WHERE library_id = ?1 \
                     ORDER BY year DESC NULLS LAST, id \
                     LIMIT ?2 OFFSET ?3",
            )
            .bind(&library_id)
            .bind(limit)
            .bind(offset)
            .fetch_all(pool)
            .await
        }
        _ => {
            // Title (default) or Path — both use title ordering.
            sqlx::query_as::<_, TvShow>(
                "SELECT id, library_id, title, provider_id, provider, \
                     poster_url, overview, year, content_rating, \
                     created_at, updated_at \
                     FROM tv_shows WHERE library_id = ?1 \
                     ORDER BY title ASC NULLS LAST, id \
                     LIMIT ?2 OFFSET ?3",
            )
            .bind(&library_id)
            .bind(limit)
            .bind(offset)
            .fetch_all(pool)
            .await
        }
    }
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    let total: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM tv_shows WHERE library_id = ?1")
        .bind(&library_id)
        .fetch_one(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok((rows, total.0))
}

/// Find TV shows in a library whose metadata is missing — either the show
/// itself has no poster, or any of its seasons have a NULL name (new seasons
/// added via re-scan that haven't been enriched yet).
pub async fn find_shows_needing_enrichment(
    pool: &SqlitePool,
    library_id: LibraryId,
) -> Result<Vec<TvShow>, ModelError> {
    sqlx::query_as::<_, TvShow>(
        "SELECT DISTINCT s.id, s.library_id, s.title, s.provider_id, s.provider, \
             s.poster_url, s.overview, s.year, s.content_rating, \
             s.created_at, s.updated_at \
             FROM tv_shows s \
             WHERE s.library_id = ?1 \
               AND (s.poster_url IS NULL \
                    OR EXISTS (SELECT 1 FROM tv_seasons \
                               WHERE show_id = s.id AND name IS NULL))",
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
             s.poster_url, s.overview, s.year, s.content_rating, \
             s.created_at, s.updated_at \
             FROM tv_shows s \
             WHERE s.library_id = ?1 \
               AND (\
                    (s.poster_url IS NULL AND s.updated_at >= ?2) \
                    OR EXISTS (SELECT 1 FROM tv_seasons ts \
                               WHERE ts.show_id = s.id \
                                 AND ts.name IS NULL \
                                 AND ts.updated_at >= ?2)\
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
pub async fn delete(write_actor: &WriteActorHandle, id: ShowId) -> Result<(), ModelError> {
    write_actor
        .delete(
            WritePriority::High,
            TableName::TvShows,
            vec!["id"],
            vec![SqlValue::text(id.to_string())],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}
