//! Repository functions for the `downloads` table.
//!
//! All typed async functions that touch this table live here — callers
//! (services, handlers) never write SQL directly.

use super::model::{Download, DownloadWithUser, NewDownload};
use crate::models::error::ModelError;
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WriteCommand};
use crate::{DownloadId, ItemId, UserId};
use sqlx::Sqlite;
use tokio::sync::oneshot;

/// Insert a new download record with an explicit caller-supplied id.
///
/// The id is minted by the caller (`request_download`) and stored in the
/// row's `id` column — the same UUID is used as the cache file name stem,
/// so the record id and cache file stay in sync.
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
                "tier_name",
                "subtitle_track_id",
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
                SqlValue::opt_text(download.tier_name.as_deref()),
                SqlValue::opt_text(
                    download
                        .subtitle_track_id
                        .as_ref()
                        .map(crate::SubtitleId::as_str),
                ),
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
        tier_name: download.tier_name.clone(),
        subtitle_track_id: download.subtitle_track_id.clone(),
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
                file_size, tier_name, subtitle_track_id, created_at, expires_at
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
                file_size, tier_name, subtitle_track_id, created_at, expires_at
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
                file_size, tier_name, subtitle_track_id, created_at, expires_at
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
                file_size, tier_name, subtitle_track_id, created_at, expires_at
         FROM downloads WHERE expires_at <= ?1",
    )
    .bind(now)
    .fetch_all(executor)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Every download row joined with its owning user's name, newest first.
///
/// Admin download view — unlike the user-scoped listings, this includes
/// expired rows so the admin can see and clean up everything.
pub async fn list_all(
    executor: impl sqlx::Executor<'_, Database = Sqlite>,
) -> Result<Vec<DownloadWithUser>, ModelError> {
    sqlx::query_as::<_, DownloadWithUser>(
        "SELECT d.id, d.user_id, d.media_item_id, d.device_id, d.file_path,\n\
                d.file_size, d.tier_name, d.subtitle_track_id, d.created_at, d.expires_at, u.username\n\
         FROM downloads d JOIN users u ON u.id = d.user_id\n\
         ORDER BY d.created_at DESC",
    )
    .fetch_all(executor)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Count non-expired downloads across all users.
pub async fn count_active(
    executor: impl sqlx::Executor<'_, Database = Sqlite>,
    now: i64,
) -> Result<i64, ModelError> {
    let row = sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM downloads WHERE expires_at > ?1")
        .bind(now)
        .fetch_one(executor)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row)
}

/// All download rows for a media item — used by the item-delete path to
/// collect cache files before the row cascades away.
pub async fn find_by_item_id(
    executor: impl sqlx::Executor<'_, Database = Sqlite>,
    item_id: ItemId,
) -> Result<Vec<Download>, ModelError> {
    sqlx::query_as::<_, Download>(
        "SELECT id, user_id, media_item_id, device_id, file_path,
                file_size, tier_name, subtitle_track_id, created_at, expires_at
         FROM downloads WHERE media_item_id = ?1",
    )
    .bind(item_id)
    .fetch_all(executor)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// All download rows for many media items — used by the library-delete path to
/// collect every item's cache files in one query before the rows cascade away.
pub async fn find_by_item_ids(
    executor: impl sqlx::Executor<'_, Database = Sqlite>,
    item_ids: &[ItemId],
) -> Result<Vec<Download>, ModelError> {
    if item_ids.is_empty() {
        return Ok(Vec::new());
    }
    let mut builder = sqlx::QueryBuilder::<Sqlite>::new(
        "SELECT id, user_id, media_item_id, device_id, file_path, \
                file_size, tier_name, subtitle_track_id, created_at, expires_at \
         FROM downloads WHERE media_item_id IN (",
    );
    let mut separated = builder.separated(", ");
    for id in item_ids {
        separated.push_bind(id.clone());
    }
    separated.push_unseparated(")");
    builder
        .build_query_as::<Download>()
        .fetch_all(executor)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// All download rows for a user — used by the user-delete path to remove
/// cached files before the FK cascade removes the rows.
pub async fn find_by_user_id(
    executor: impl sqlx::Executor<'_, Database = Sqlite>,
    user_id: UserId,
) -> Result<Vec<Download>, ModelError> {
    sqlx::query_as::<_, Download>(
        "SELECT id, user_id, media_item_id, device_id, file_path,
                file_size, tier_name, subtitle_track_id, created_at, expires_at
         FROM downloads WHERE user_id = ?1",
    )
    .bind(user_id)
    .fetch_all(executor)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}
