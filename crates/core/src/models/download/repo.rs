//! Repository functions for the `downloads` table (ADR-014).
//!
//! All typed async functions that touch this table live here — callers
//! (services, handlers) never write SQL directly.

use super::model::{Download, NewDownload};
use crate::models::error::ModelError;
use crate::{DownloadId, UserId};
use sqlx::Sqlite;

/// Insert a new download record with an explicit caller-supplied id.
///
/// The id is minted by the caller (`request_download`) and stored in the
/// row's `id` column — the same UUID is used as the cache file name stem
/// (ADR-030 decision 7) so the record id and cache file stay in sync.
pub async fn insert(
    executor: impl sqlx::Executor<'_, Database = Sqlite>,
    id: DownloadId,
    download: &NewDownload,
) -> Result<Download, ModelError> {
    sqlx::query_as::<_, Download>(
        "INSERT INTO downloads (id, user_id, media_item_id, device_id, file_path,
               file_size, created_at, expires_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
         RETURNING id, user_id, media_item_id, device_id, file_path,
                   file_size, created_at, expires_at",
    )
    .bind(id)
    .bind(&download.user_id)
    .bind(&download.media_item_id)
    .bind(&download.device_id)
    .bind(&download.file_path)
    .bind(download.file_size)
    .bind(download.created_at)
    .bind(download.expires_at)
    .fetch_one(executor)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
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
    executor: impl sqlx::Executor<'_, Database = Sqlite>,
    id: DownloadId,
) -> Result<bool, ModelError> {
    let result = sqlx::query("DELETE FROM downloads WHERE id = ?1")
        .bind(id)
        .execute(executor)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(result.rows_affected() > 0)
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
