use crate::models::error::ModelError;
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WriteCommand};
use crate::{LibraryId, UserId};
use sqlx::SqlitePool;
use tokio::sync::oneshot;

/// Idempotent: inserting a duplicate (user_id, library_id) pair is a no-op.
pub async fn grant(
    write_actor: &WriteActorHandle,
    user_id: UserId,
    library_id: LibraryId,
) -> Result<(), ModelError> {
    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::GenericInsert {
            table: TableName::UserLibraries,
            columns: vec!["user_id", "library_id"],
            values: vec![
                SqlValue::text(user_id.to_string()),
                SqlValue::text(library_id.to_string()),
            ],
            reply: tx,
        })
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    match rx.await {
        Ok(Ok(_)) => Ok(()),
        Ok(Err(e)) => {
            if e.is_unique_violation() {
                // Idempotent — duplicate insert is a no-op.
                Ok(())
            } else {
                Err(ModelError::DatabaseError(e.to_string()))
            }
        }
        Err(_) => Err(ModelError::DatabaseError("write actor stopped".to_string())),
    }
}

/// Idempotent: deleting a missing row is a no-op.
pub async fn revoke(
    write_actor: &WriteActorHandle,
    user_id: UserId,
    library_id: LibraryId,
) -> Result<(), ModelError> {
    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::GenericDelete {
            table: TableName::UserLibraries,
            filter_columns: vec!["user_id", "library_id"],
            filter_values: vec![
                SqlValue::text(user_id.to_string()),
                SqlValue::text(library_id.to_string()),
            ],
            reply: tx,
        })
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    rx.await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}

/// Deletes all the user's rows, then inserts the new set; each write goes through
/// the actor, which batches opportunistically into one transaction.
pub async fn set_libraries(
    write_actor: &WriteActorHandle,
    user_id: UserId,
    library_ids: &[LibraryId],
) -> Result<(), ModelError> {
    delete_by_user(write_actor, user_id.clone()).await?;
    for lib_id in library_ids {
        grant(write_actor, user_id.clone(), lib_id.clone()).await?;
    }
    Ok(())
}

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

    Ok(rows.into_iter().map(|row| row.library_id).collect())
}

/// An indexed point lookup for callers that need one library's answer (e.g. the
/// HLS route's per-request re-check) without materialising the whole grant set.
pub async fn exists(
    pool: &SqlitePool,
    user_id: UserId,
    library_id: LibraryId,
) -> Result<bool, ModelError> {
    let row: Option<(i64,)> = sqlx::query_as(
        "SELECT 1 FROM user_libraries WHERE user_id = ?1 AND library_id = ?2 LIMIT 1",
    )
    .bind(user_id)
    .bind(library_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.is_some())
}

pub async fn delete_by_user(
    write_actor: &WriteActorHandle,
    user_id: UserId,
) -> Result<(), ModelError> {
    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::GenericDelete {
            table: TableName::UserLibraries,
            filter_columns: vec!["user_id"],
            filter_values: vec![SqlValue::text(user_id.to_string())],
            reply: tx,
        })
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    rx.await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}

#[derive(Debug, sqlx::FromRow)]
struct LibraryIdRow {
    library_id: LibraryId,
}
