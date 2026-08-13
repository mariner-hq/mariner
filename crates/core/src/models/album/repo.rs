use super::model::{Album, NewAlbum};
use crate::domain::{AlbumId, ArtistId};
use crate::models::error::ModelError;
use crate::write_actor::{SqlValue, TableName, WriteActorHandle};
use sqlx::SqlitePool;

// ---------------------------------------------------------------------------
// Album repository functions
// ---------------------------------------------------------------------------

/// Insert a new album and return the full row with its generated id.
///
/// Takes an explicit `&mut Transaction` because the pre-validation
/// (artist FK check) requires a second executor call on the same connection.
pub async fn insert(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    new: &NewAlbum,
) -> Result<Album, ModelError> {
    crate::models::artist::find_by_id(&mut **tx, new.artist_id()).await?;

    let id = AlbumId::new();
    sqlx::query_as::<_, Album>(
        "INSERT INTO albums (id, artist_id, title, year, provider_id, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) \
             RETURNING id, artist_id, title, year, provider_id, created_at, updated_at",
    )
    .bind(id)
    .bind(new.artist_id())
    .bind(new.title())
    .bind(new.year())
    .bind(new.provider_id())
    .bind(new.created_at())
    .bind(new.updated_at())
    .fetch_one(&mut **tx)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find an album by its id.
pub async fn find_by_id(
    executor: impl sqlx::Executor<'_, Database = sqlx::Sqlite>,
    id: AlbumId,
) -> Result<Album, ModelError> {
    sqlx::query_as::<_, Album>(
        "SELECT id, artist_id, title, year, provider_id, created_at, updated_at \
             FROM albums WHERE id = ?1",
    )
    .bind(&id)
    .fetch_optional(executor)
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

/// Batch-count albums per artist — one query instead of N.
///
/// Returns a map from artist_id → count. Artists with zero albums are
/// omitted from the result.
pub async fn counts_by_artist_ids(
    pool: &SqlitePool,
    artist_ids: &[ArtistId],
) -> Result<std::collections::HashMap<ArtistId, i64>, ModelError> {
    if artist_ids.is_empty() {
        return Ok(std::collections::HashMap::new());
    }

    let mut builder =
        sqlx::QueryBuilder::new("SELECT artist_id, COUNT(*) FROM albums WHERE artist_id IN (");
    let mut separated = builder.separated(", ");
    for id in artist_ids {
        separated.push_bind(id);
    }
    separated.push_unseparated(") GROUP BY artist_id");

    let rows: Vec<(ArtistId, i64)> = builder
        .build_query_as()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(rows.into_iter().collect())
}

/// Find an album by artist id and title, returning `None` if no match.
pub async fn find_by_artist_id_and_title(
    executor: impl sqlx::Executor<'_, Database = sqlx::Sqlite>,
    artist_id: ArtistId,
    title: &str,
) -> Result<Option<Album>, ModelError> {
    sqlx::query_as::<_, Album>(
        "SELECT id, artist_id, title, year, provider_id, created_at, updated_at \
             FROM albums WHERE artist_id = ?1 AND title = ?2",
    )
    .bind(artist_id)
    .bind(title)
    .fetch_optional(executor)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Delete an album by its id.
///
/// Returns `DatabaseError` if a foreign key constraint is triggered
/// (e.g. the album still has linked media_items — `ON DELETE RESTRICT`).
pub async fn delete(write_actor: &WriteActorHandle, id: AlbumId) -> Result<(), ModelError> {
    write_actor
        .delete(
            TableName::Albums,
            vec!["id"],
            vec![SqlValue::text(id.to_string())],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}

/// Convenience wrapper that calls [`insert`] inside a short-lived transaction.
/// Use this when you have a `&SqlitePool` (e.g. in tests) rather than an
/// existing transaction.
#[cfg(any(test, feature = "test-utils"))]
pub async fn insert_via_pool(pool: &SqlitePool, new: &NewAlbum) -> Result<Album, ModelError> {
    let mut tx = pool
        .begin()
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    let album = insert(&mut tx, new).await?;
    tx.commit()
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(album)
}
