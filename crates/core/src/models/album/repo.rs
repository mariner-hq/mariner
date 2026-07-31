use super::model::{Album, NewAlbum};
use crate::domain::{AlbumId, ArtistId};
use crate::models::error::ModelError;
use sqlx::SqlitePool;

// ---------------------------------------------------------------------------
// Album repository functions
// ---------------------------------------------------------------------------

/// Insert a new album and return the full row with its generated id.
///
/// Validates that the referenced artist exists before inserting, so callers
/// get a typed `ArtistNotFound` instead of an opaque FK constraint error.
pub async fn insert(pool: &SqlitePool, new: &NewAlbum) -> Result<Album, ModelError> {
    // Pre-validate that the artist exists — produces ArtistNotFound,
    // not a raw DatabaseError("FOREIGN KEY constraint failed").
    crate::models::artist::find_by_id(pool, new.artist_id()).await?;

    sqlx::query_as::<_, Album>(
        "INSERT INTO albums (artist_id, title, year, provider_id, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6) \
             RETURNING id, artist_id, title, year, provider_id, created_at, updated_at",
    )
    .bind(new.artist_id())
    .bind(new.title())
    .bind(new.year())
    .bind(new.provider_id())
    .bind(new.created_at())
    .bind(new.updated_at())
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find an album by its id.
pub async fn find_by_id(pool: &SqlitePool, id: AlbumId) -> Result<Album, ModelError> {
    sqlx::query_as::<_, Album>(
        "SELECT id, artist_id, title, year, provider_id, created_at, updated_at \
             FROM albums WHERE id = ?1",
    )
    .bind(id)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?
    .ok_or_else(|| ModelError::AlbumNotFound(id.to_string()))
}

/// Find all albums belonging to an artist, ordered by year then title.
pub async fn find_by_artist_id(
    pool: &SqlitePool,
    artist_id: ArtistId,
) -> Result<Vec<Album>, ModelError> {
    sqlx::query_as::<_, Album>(
        "SELECT id, artist_id, title, year, provider_id, created_at, updated_at \
             FROM albums WHERE artist_id = ?1 ORDER BY year, title",
    )
    .bind(artist_id)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Delete an album by its id.
///
/// Returns `DatabaseError` if a foreign key constraint is triggered
/// (e.g. the album still has linked media_items — `ON DELETE RESTRICT`).
pub async fn delete(pool: &SqlitePool, id: AlbumId) -> Result<(), ModelError> {
    sqlx::query("DELETE FROM albums WHERE id = ?1")
        .bind(id)
        .execute(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(())
}
