use super::model::{NewTvShow, ShowMetadataUpdate, TvShow};
use crate::domain::{LibraryId, ShowId};
use crate::models::error::ModelError;
use crate::write_actor::{SqlValue, TableName, WriteActorHandle};
use sqlx::SqlitePool;

// ---------------------------------------------------------------------------
// TvShow repository functions
// ---------------------------------------------------------------------------

/// Insert a new TV show and return the full row with its generated id.
pub async fn insert(
    executor: impl sqlx::Executor<'_, Database = sqlx::Sqlite>,
    new: &NewTvShow,
) -> Result<TvShow, ModelError> {
    let id = ShowId::new();
    sqlx::query_as::<_, TvShow>(
        "INSERT INTO tv_shows (id, library_id, title, provider_id, provider, \
             poster_url, overview, year, content_rating, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, NULL, NULL, NULL, NULL, ?6, ?7) \
             RETURNING id, library_id, title, provider_id, provider, \
             poster_url, overview, year, content_rating, created_at, updated_at",
    )
    .bind(id)
    .bind(&new.library_id)
    .bind(&new.title)
    .bind(&new.provider_id)
    .bind(&new.provider)
    .bind(new.created_at)
    .bind(new.updated_at)
    .fetch_one(executor)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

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

/// Update a show's metadata fields (poster, overview, year, content_rating).
pub async fn update_metadata(
    executor: impl sqlx::Executor<'_, Database = sqlx::Sqlite>,
    id: ShowId,
    update: &ShowMetadataUpdate<'_>,
) -> Result<(), ModelError> {
    let now = crate::util::now_secs()?;
    sqlx::query(
        "UPDATE tv_shows SET provider_id = ?2, provider = ?3, \
             poster_url = ?4, overview = ?5, year = ?6, content_rating = ?7, \
             updated_at = ?8 WHERE id = ?1",
    )
    .bind(&id)
    .bind(update.provider_id)
    .bind(update.provider)
    .bind(update.poster_url)
    .bind(update.overview)
    .bind(update.year)
    .bind(update.content_rating)
    .bind(now)
    .execute(executor)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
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

/// Delete a TV show by its id.
///
/// Returns `DatabaseError` if a foreign key constraint is triggered
/// (e.g. the show still has seasons — `ON DELETE RESTRICT`).
pub async fn delete(write_actor: &WriteActorHandle, id: ShowId) -> Result<(), ModelError> {
    write_actor
        .delete(
            TableName::TvShows,
            vec!["id"],
            vec![SqlValue::text(id.to_string())],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}
