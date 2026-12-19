//! Backup model — one row per database backup file.

use crate::BackupId;
use crate::models::error::ModelError;
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WriteCommand};
use sqlx::SqlitePool;
use tokio::sync::oneshot;

/// A database backup row.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct Backup {
    pub id: BackupId,
    pub file_path: String,
    pub size_bytes: i64,
    /// The username of the admin who created the backup (displayed in the
    /// admin Backups table). `None` for pre-username rows.
    pub created_by: Option<String>,
    pub created_at: i64,
}

/// Every backup, newest first.
pub async fn find_all(pool: &SqlitePool) -> Result<Vec<Backup>, ModelError> {
    sqlx::query_as!(
        Backup,
        "SELECT id AS \"id!: BackupId\", \
                file_path AS \"file_path!: String\", \
                size_bytes AS \"size_bytes!: i64\", \
                created_by AS \"created_by?: String\", \
                created_at AS \"created_at!: i64\" \
         FROM backups ORDER BY created_at DESC",
    )
    .fetch_all(pool)
    .await
    .map_err(ModelError::from)
}

/// A single backup by id.
pub async fn find_by_id(pool: &SqlitePool, id: BackupId) -> Result<Backup, ModelError> {
    sqlx::query_as!(
        Backup,
        "SELECT id AS \"id!: BackupId\", \
                file_path AS \"file_path!: String\", \
                size_bytes AS \"size_bytes!: i64\", \
                created_by AS \"created_by?: String\", \
                created_at AS \"created_at!: i64\" \
         FROM backups WHERE id = ?1",
        &id
    )
    .fetch_optional(pool)
    .await
    .map_err(ModelError::from)?
    .ok_or_else(|| ModelError::BackupNotFound(id.to_string()))
}

/// Insert a backup row.
pub async fn insert(write_actor: &WriteActorHandle, backup: &Backup) -> Result<(), ModelError> {
    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::GenericInsert {
            table: TableName::Backups,
            columns: vec!["id", "file_path", "size_bytes", "created_by", "created_at"],
            values: vec![
                SqlValue::text(backup.id.to_string()),
                SqlValue::text(&backup.file_path),
                SqlValue::integer(backup.size_bytes),
                SqlValue::opt_text(backup.created_by.as_deref()),
                SqlValue::integer(backup.created_at),
            ],
            reply: tx,
        })
        .await
        .map_err(ModelError::from)?;
    rx.await
        .map_err(|_| ModelError::WriteUnavailable("write actor stopped".to_string()))?
        .map_err(ModelError::from)?;
    Ok(())
}

/// Delete a backup row. Idempotent — `Ok()` whether or not it existed.
pub async fn delete(write_actor: &WriteActorHandle, id: BackupId) -> Result<(), ModelError> {
    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::GenericDelete {
            table: TableName::Backups,
            filter_columns: vec!["id"],
            filter_values: vec![SqlValue::text(id.to_string())],
            reply: tx,
        })
        .await
        .map_err(ModelError::from)?;
    rx.await
        .map_err(|_| ModelError::WriteUnavailable("write actor stopped".to_string()))?
        .map_err(ModelError::from)?;
    Ok(())
}
