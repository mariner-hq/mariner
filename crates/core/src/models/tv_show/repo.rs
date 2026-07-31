use super::model::{NewTvShow, TvShow};
use crate::domain::{LibraryId, ShowId};
use crate::models::error::ModelError;
use sqlx::SqlitePool;

// ---------------------------------------------------------------------------
// TvShow repository functions
// ---------------------------------------------------------------------------

/// Insert a new TV show and return the full row with its generated id.
pub async fn insert(pool: &SqlitePool, new: &NewTvShow) -> Result<TvShow, ModelError> {
    sqlx::query_as::<_, TvShow>(
        "INSERT INTO tv_shows (library_id, title, provider_id, provider, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6) \
             RETURNING id, library_id, title, provider_id, provider, created_at, updated_at",
    )
    .bind(new.library_id)
    .bind(&new.title)
    .bind(&new.provider_id)
    .bind(&new.provider)
    .bind(new.created_at)
    .bind(new.updated_at)
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find a TV show by its id.
pub async fn find_by_id(pool: &SqlitePool, id: ShowId) -> Result<TvShow, ModelError> {
    sqlx::query_as::<_, TvShow>(
        "SELECT id, library_id, title, provider_id, provider, created_at, updated_at \
             FROM tv_shows WHERE id = ?1",
    )
    .bind(id)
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
        "SELECT id, library_id, title, provider_id, provider, created_at, updated_at \
             FROM tv_shows WHERE library_id = ?1 ORDER BY title",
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
pub async fn delete(pool: &SqlitePool, id: ShowId) -> Result<(), ModelError> {
    sqlx::query("DELETE FROM tv_shows WHERE id = ?1")
        .bind(id)
        .execute(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(())
}
