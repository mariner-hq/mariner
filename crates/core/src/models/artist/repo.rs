use super::model::{Artist, NewArtist};
use crate::domain::ArtistId;
use crate::models::error::ModelError;
use sqlx::SqlitePool;

// ---------------------------------------------------------------------------
// Artist repository functions
// ---------------------------------------------------------------------------

/// Insert a new artist and return the full row with its generated id.
pub async fn insert(pool: &SqlitePool, new: &NewArtist) -> Result<Artist, ModelError> {
    sqlx::query_as::<_, Artist>(
        "INSERT INTO artists (name, provider_id, provider, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5) \
             RETURNING id, name, provider_id, provider, created_at, updated_at",
    )
    .bind(new.name())
    .bind(new.provider_id())
    .bind(new.provider())
    .bind(new.created_at())
    .bind(new.updated_at())
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find an artist by its id.
pub async fn find_by_id(pool: &SqlitePool, id: ArtistId) -> Result<Artist, ModelError> {
    sqlx::query_as::<_, Artist>(
        "SELECT id, name, provider_id, provider, created_at, updated_at \
             FROM artists WHERE id = ?1",
    )
    .bind(id)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?
    .ok_or_else(|| ModelError::ArtistNotFound(id.to_string()))
}

/// Find an artist by name (case-sensitive exact match).
pub async fn find_by_name(pool: &SqlitePool, name: &str) -> Result<Option<Artist>, ModelError> {
    sqlx::query_as::<_, Artist>(
        "SELECT id, name, provider_id, provider, created_at, updated_at \
             FROM artists WHERE name = ?1",
    )
    .bind(name)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Delete an artist by its id.
///
/// Returns `DatabaseError` if a foreign key constraint is triggered
/// (e.g. the artist still has albums — `ON DELETE RESTRICT`).
pub async fn delete(pool: &SqlitePool, id: ArtistId) -> Result<(), ModelError> {
    sqlx::query("DELETE FROM artists WHERE id = ?1")
        .bind(id)
        .execute(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(())
}
