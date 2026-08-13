use super::model::{Artist, NewArtist};
use crate::domain::ArtistId;
use crate::models::error::ModelError;
use crate::write_actor::{SqlValue, TableName, WriteActorHandle};
use sqlx::SqlitePool;

// ---------------------------------------------------------------------------
// Artist repository functions
// ---------------------------------------------------------------------------

/// Insert a new artist and return the full row with its generated id.
pub async fn insert(
    executor: impl sqlx::Executor<'_, Database = sqlx::Sqlite>,
    new: &NewArtist,
) -> Result<Artist, ModelError> {
    let id = ArtistId::new();
    sqlx::query_as::<_, Artist>(
        "INSERT INTO artists (id, name, provider_id, provider, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6) \
             RETURNING id, name, provider_id, provider, created_at, updated_at",
    )
    .bind(id)
    .bind(new.name())
    .bind(new.provider_id())
    .bind(new.provider())
    .bind(new.created_at())
    .bind(new.updated_at())
    .fetch_one(executor)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find all artists across every library, ordered by name.
pub async fn find_all(pool: &SqlitePool) -> Result<Vec<Artist>, ModelError> {
    sqlx::query_as::<_, Artist>(
        "SELECT id, name, provider_id, provider, created_at, updated_at \
             FROM artists ORDER BY name",
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find an artist by its id.
pub async fn find_by_id(
    executor: impl sqlx::Executor<'_, Database = sqlx::Sqlite>,
    id: ArtistId,
) -> Result<Artist, ModelError> {
    sqlx::query_as::<_, Artist>(
        "SELECT id, name, provider_id, provider, created_at, updated_at \
             FROM artists WHERE id = ?1",
    )
    .bind(&id)
    .fetch_optional(executor)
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

/// Find an artist by name (case-insensitive), returning `None` if no match.
/// Used by the enrichment pipeline to avoid duplicates from providers with
/// inconsistent casing.
pub async fn find_by_name_case_insensitive(
    executor: impl sqlx::Executor<'_, Database = sqlx::Sqlite>,
    name: &str,
) -> Result<Option<Artist>, ModelError> {
    sqlx::query_as::<_, Artist>(
        "SELECT id, name, provider_id, provider, created_at, updated_at \
             FROM artists WHERE LOWER(name) = LOWER(?1)",
    )
    .bind(name)
    .fetch_optional(executor)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Delete an artist by its id.
///
/// Returns `DatabaseError` if a foreign key constraint is triggered
/// (e.g. the artist still has albums — `ON DELETE RESTRICT`).
pub async fn delete(write_actor: &WriteActorHandle, id: ArtistId) -> Result<(), ModelError> {
    write_actor
        .delete(
            TableName::Artists,
            vec!["id"],
            vec![SqlValue::text(id.to_string())],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}
