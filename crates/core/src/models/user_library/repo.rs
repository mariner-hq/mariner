//! User-library access repository (MAR-033).

use crate::domain::{LibraryId, UserId};
use crate::models::error::ModelError;
use sqlx::SqlitePool;

/// Grant a user access to a library. Idempotent — inserting a duplicate
/// (user_id, library_id) pair is a no-op (ON CONFLICT IGNORE).
pub async fn grant(
    pool: &SqlitePool,
    user_id: UserId,
    library_id: LibraryId,
) -> Result<(), ModelError> {
    sqlx::query("INSERT OR IGNORE INTO user_libraries (user_id, library_id) VALUES (?1, ?2)")
        .bind(user_id)
        .bind(library_id)
        .execute(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}

/// Revoke a user's access to a library. Idempotent — deleting a row that
/// does not exist is a no-op.
pub async fn revoke(
    pool: &SqlitePool,
    user_id: UserId,
    library_id: LibraryId,
) -> Result<(), ModelError> {
    sqlx::query("DELETE FROM user_libraries WHERE user_id = ?1 AND library_id = ?2")
        .bind(user_id)
        .bind(library_id)
        .execute(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}

/// Replace a user's entire library access list. Atomically deletes all
/// existing rows for the user, then inserts the new set.
///
/// The sqlx `Transaction` auto-rolls back on drop if any mid-loop insert
/// fails and the error propagates via `?` — no explicit rollback needed.
pub async fn set_libraries(
    pool: &SqlitePool,
    user_id: UserId,
    library_ids: &[LibraryId],
) -> Result<(), ModelError> {
    let mut tx = pool
        .begin()
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    sqlx::query("DELETE FROM user_libraries WHERE user_id = ?1")
        .bind(user_id.clone())
        .execute(&mut *tx)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    for lib_id in library_ids {
        sqlx::query("INSERT OR IGNORE INTO user_libraries (user_id, library_id) VALUES (?1, ?2)")
            .bind(user_id.clone())
            .bind(lib_id)
            .execute(&mut *tx)
            .await
            .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    }

    tx.commit()
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}

/// Return the library IDs this user is explicitly granted access to.
/// Admins are typically never queried through this — they see all libraries.
pub async fn find_for_user(
    pool: &SqlitePool,
    user_id: UserId,
) -> Result<Vec<LibraryId>, ModelError> {
    let rows: Vec<LibraryIdRow> =
        sqlx::query_as("SELECT library_id FROM user_libraries WHERE user_id = ?1")
            .bind(user_id)
            .fetch_all(pool)
            .await
            .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(rows.into_iter().map(|r| r.library_id).collect())
}

/// Delete all library grants for a user (e.g. when deleting a user account).
pub async fn delete_by_user(pool: &SqlitePool, user_id: UserId) -> Result<(), ModelError> {
    sqlx::query("DELETE FROM user_libraries WHERE user_id = ?1")
        .bind(user_id)
        .execute(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}

// sqlx::query_as needs a named struct.
#[derive(Debug, sqlx::FromRow)]
struct LibraryIdRow {
    library_id: LibraryId,
}
