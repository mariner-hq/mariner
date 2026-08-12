//! Repository functions for the `downloads` table (ADR-014).
//!
//! All typed async functions that touch this table live here — callers
//! (services, handlers) never write SQL directly.

use super::model::{Download, NewDownload};
use crate::models::error::ModelError;
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WriteCommand};
use crate::{DownloadId, UserId};
use sqlx::Sqlite;
use tokio::sync::oneshot;

/// Insert a new download record with an explicit caller-supplied id.
///
/// The id is minted by the caller (`request_download`) and stored in the
/// row's `id` column — the same UUID is used as the cache file name stem
/// (ADR-030 decision 7) so the record id and cache file stay in sync.
pub async fn insert(
    write_actor: &WriteActorHandle,
    id: DownloadId,
    download: &NewDownload,
) -> Result<Download, ModelError> {
    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::GenericInsert {
            table: TableName::Downloads,
            columns: vec![
                "id",
                "user_id",
                "media_item_id",
                "device_id",
                "file_path",
                "file_size",
                "created_at",
                "expires_at",
            ],
            values: vec![
                SqlValue::text(id.to_string()),
                SqlValue::text(download.user_id.to_string()),
                SqlValue::text(download.media_item_id.to_string()),
                SqlValue::text(&download.device_id),
                SqlValue::text(&download.file_path),
                SqlValue::integer(download.file_size),
                SqlValue::integer(download.created_at),
                SqlValue::integer(download.expires_at),
            ],
            reply: tx,
        })
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    rx.await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(Download {
        id,
        user_id: download.user_id.clone(),
        media_item_id: download.media_item_id.clone(),
        device_id: download.device_id.clone(),
        file_path: download.file_path.clone(),
        file_size: download.file_size,
        created_at: download.created_at,
        expires_at: download.expires_at,
    })
}

/// Find a download by its ID.
pub async fn find_by_id(
    executor: impl sqlx::Executor<'_, Database = Sqlite>,
    id: DownloadId,
) -> Result<Download, ModelError> {
    sqlx::query_as::<_, Download>(
        "SELECT id, user_id, media_item_id, device_id, file_path,
                file_size, created_at, expires_at
         FROM downloads WHERE id = ?1",
    )
    .bind(&id)
    .fetch_optional(executor)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?
    .ok_or(ModelError::DownloadNotFound(id.to_string()))
}

/// Find all non-expired downloads for a given user and device.
pub async fn find_active_by_user_and_device(
    executor: impl sqlx::Executor<'_, Database = Sqlite>,
    user_id: UserId,
    device_id: &str,
    now: i64,
) -> Result<Vec<Download>, ModelError> {
    sqlx::query_as::<_, Download>(
        "SELECT id, user_id, media_item_id, device_id, file_path,
                file_size, created_at, expires_at
         FROM downloads
         WHERE user_id = ?1 AND device_id = ?2 AND expires_at > ?3
         ORDER BY created_at DESC",
    )
    .bind(user_id)
    .bind(device_id)
    .bind(now)
    .fetch_all(executor)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find all non-expired downloads for a given user (across all devices).
pub async fn find_active_by_user(
    executor: impl sqlx::Executor<'_, Database = Sqlite>,
    user_id: UserId,
    now: i64,
) -> Result<Vec<Download>, ModelError> {
    sqlx::query_as::<_, Download>(
        "SELECT id, user_id, media_item_id, device_id, file_path,
                file_size, created_at, expires_at
         FROM downloads
         WHERE user_id = ?1 AND expires_at > ?2
         ORDER BY created_at DESC",
    )
    .bind(user_id)
    .bind(now)
    .fetch_all(executor)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Count non-expired downloads for a user and device.
pub async fn count_active_by_user_and_device(
    executor: impl sqlx::Executor<'_, Database = Sqlite>,
    user_id: UserId,
    device_id: &str,
    now: i64,
) -> Result<i64, ModelError> {
    let row = sqlx::query_scalar::<_, i64>(
        "SELECT COUNT(*) FROM downloads
         WHERE user_id = ?1 AND device_id = ?2 AND expires_at > ?3",
    )
    .bind(user_id)
    .bind(device_id)
    .bind(now)
    .fetch_one(executor)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(row)
}

/// Delete a download record by ID (returns true if a row was deleted).
pub async fn delete_by_id(
    write_actor: &WriteActorHandle,
    id: DownloadId,
) -> Result<bool, ModelError> {
    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::GenericDelete {
            table: TableName::Downloads,
            filter_columns: vec!["id"],
            filter_values: vec![SqlValue::text(id.to_string())],
            reply: tx,
        })
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    let rows = rx
        .await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(rows > 0)
}

/// Find all expired download records (for background cleanup).
pub async fn find_expired(
    executor: impl sqlx::Executor<'_, Database = Sqlite>,
    now: i64,
) -> Result<Vec<Download>, ModelError> {
    sqlx::query_as::<_, Download>(
        "SELECT id, user_id, media_item_id, device_id, file_path,
                file_size, created_at, expires_at
         FROM downloads WHERE expires_at <= ?1",
    )
    .bind(now)
    .fetch_all(executor)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}
