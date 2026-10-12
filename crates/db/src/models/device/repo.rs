//! Device repository — typed access to the `devices` table.

use super::model::{Device, DeviceWithCounts, DeviceWithUser, NewDevice};
use crate::models::error::ModelError;
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WriteCommand, WritePriority};
use crate::{DeviceId, UserId};
use sqlx::SqlitePool;
use tokio::sync::oneshot;

const INSERT_COLUMNS: [&str; 13] = [
    "id",
    "user_id",
    "token",
    "kind",
    "label",
    "name",
    "platform",
    "browser",
    "model",
    "first_seen_at",
    "last_seen_at",
    "created_at",
    "updated_at",
];

fn insert_values(new: &NewDevice) -> Vec<SqlValue> {
    vec![
        SqlValue::text(new.id.to_string()),
        SqlValue::text(new.user_id.to_string()),
        SqlValue::text(&new.token),
        SqlValue::text(&new.kind),
        new.label.clone().map_or(SqlValue::null(), SqlValue::text),
        SqlValue::null(),
        new.platform
            .clone()
            .map_or(SqlValue::null(), SqlValue::text),
        new.browser.clone().map_or(SqlValue::null(), SqlValue::text),
        new.model.clone().map_or(SqlValue::null(), SqlValue::text),
        SqlValue::integer(new.first_seen_at),
        SqlValue::integer(new.last_seen_at),
        SqlValue::integer(new.first_seen_at),
        SqlValue::integer(new.last_seen_at),
    ]
}

/// Insert a new device row.
pub async fn insert(write_actor: &WriteActorHandle, new: &NewDevice) -> Result<Device, ModelError> {
    write_actor
        .insert(
            WritePriority::High,
            TableName::Devices,
            INSERT_COLUMNS.to_vec(),
            insert_values(new),
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(Device {
        id: new.id.clone(),
        user_id: new.user_id.clone(),
        token: new.token.clone(),
        kind: new.kind.clone(),
        label: new.label.clone(),
        name: None,
        platform: new.platform.clone(),
        browser: new.browser.clone(),
        model: new.model.clone(),
        first_seen_at: new.first_seen_at,
        last_seen_at: new.last_seen_at,
        merged_into_id: None,
        created_at: new.first_seen_at,
        updated_at: new.last_seen_at,
    })
}

/// Find a device by its opaque id.
pub async fn find_by_id(pool: &SqlitePool, id: &DeviceId) -> Result<Option<Device>, ModelError> {
    sqlx::query_as::<_, Device>(
        "SELECT id, user_id, token, kind, label, name, platform, browser, model, \
                first_seen_at, last_seen_at, merged_into_id, created_at, updated_at \
         FROM devices WHERE id = ?1",
    )
    .bind(id.to_string())
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find a device by the token a client presented, scoped to the account — a
/// token from another account mints a fresh device rather than leaking across.
pub async fn find_by_token_for_user(
    pool: &SqlitePool,
    user_id: &UserId,
    token: &str,
) -> Result<Option<Device>, ModelError> {
    sqlx::query_as::<_, Device>(
        "SELECT id, user_id, token, kind, label, name, platform, browser, model, \
                first_seen_at, last_seen_at, merged_into_id, created_at, updated_at \
         FROM devices WHERE user_id = ?1 AND token = ?2",
    )
    .bind(user_id.to_string())
    .bind(token)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// One account's devices (merged ones excluded), newest-seen first.
pub async fn list_for_user(
    pool: &SqlitePool,
    user_id: &UserId,
) -> Result<Vec<DeviceWithCounts>, ModelError> {
    sqlx::query_as::<_, DeviceWithCounts>(
        "SELECT d.id, d.user_id, d.kind, d.label, d.name, d.platform, d.browser, d.model, \
                d.first_seen_at, d.last_seen_at, \
                COUNT(s.id) AS session_count, \
                COALESCE(SUM(CASE WHEN s.expires_at > unixepoch() THEN 1 ELSE 0 END), 0) \
                    AS active_session_count \
         FROM devices d \
         LEFT JOIN sessions s ON s.device_id = d.id \
         WHERE d.user_id = ?1 AND d.merged_into_id IS NULL \
         GROUP BY d.id \
         ORDER BY d.last_seen_at DESC",
    )
    .bind(user_id.to_string())
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Every device with its owning user — the admin device list.
pub async fn list_all(pool: &SqlitePool) -> Result<Vec<DeviceWithUser>, ModelError> {
    sqlx::query_as::<_, DeviceWithUser>(
        "SELECT d.id, d.user_id, u.username, u.display_name, d.kind, d.label, d.name, \
                d.platform, d.browser, d.model, d.first_seen_at, d.last_seen_at, \
                COUNT(s.id) AS session_count, \
                COALESCE(SUM(CASE WHEN s.expires_at > unixepoch() THEN 1 ELSE 0 END), 0) \
                    AS active_session_count \
         FROM devices d JOIN users u ON u.id = d.user_id \
         LEFT JOIN sessions s ON s.device_id = d.id \
         WHERE d.merged_into_id IS NULL \
         GROUP BY d.id \
         ORDER BY d.last_seen_at DESC",
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Bump a device's `last_seen_at`.
pub async fn touch(
    write_actor: &WriteActorHandle,
    id: &DeviceId,
    now: i64,
) -> Result<(), ModelError> {
    write_actor
        .update(
            WritePriority::Low,
            TableName::Devices,
            vec!["last_seen_at", "updated_at"],
            vec![SqlValue::integer(now), SqlValue::integer(now)],
            vec!["id"],
            vec![SqlValue::text(id.to_string())],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}

/// Set a user-facing name on a device.
pub async fn rename(
    write_actor: &WriteActorHandle,
    id: &DeviceId,
    name: Option<&str>,
    now: i64,
) -> Result<(), ModelError> {
    write_actor
        .update(
            WritePriority::High,
            TableName::Devices,
            vec!["name", "updated_at"],
            vec![
                name.map_or(SqlValue::null(), SqlValue::text),
                SqlValue::integer(now),
            ],
            vec!["id"],
            vec![SqlValue::text(id.to_string())],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}

/// Merge `from` into `into`: every session on the source is re-pointed at the
/// target, any device that had been merged into the source is re-pointed at the
/// target directly (flattening the chain), and the source is marked merged (so
/// it disappears from the list but its history is preserved). `into`'s
/// `last_seen_at` is advanced to `last_seen_at` (the newest of the two) so the
/// surviving entry reflects recent activity on either device. Both must belong
/// to the same account — the caller enforces that.
pub async fn merge(
    write_actor: &WriteActorHandle,
    from: &DeviceId,
    into: &DeviceId,
    last_seen_at: i64,
    now: i64,
) -> Result<(), ModelError> {
    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::MergeDevices {
            from: from.clone(),
            into: into.clone(),
            last_seen_at,
            now,
            reply: tx,
        })
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    rx.await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}

/// Delete a device and every device merged into it (one atomic statement).
pub async fn delete_tree(write_actor: &WriteActorHandle, id: &DeviceId) -> Result<(), ModelError> {
    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::DeleteDeviceTree {
            id: id.clone(),
            reply: tx,
        })
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    rx.await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}

/// Delete a device. Sessions keep their history but their `device_id` is set
/// NULL by the FK (`ON DELETE SET NULL`).
pub async fn delete(write_actor: &WriteActorHandle, id: &DeviceId) -> Result<(), ModelError> {
    write_actor
        .delete(
            WritePriority::High,
            TableName::Devices,
            vec!["id"],
            vec![SqlValue::text(id.to_string())],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}

/// Revoke every session on a device. Returns the number of sessions removed.
pub async fn revoke_sessions(
    write_actor: &WriteActorHandle,
    id: &DeviceId,
) -> Result<u64, ModelError> {
    write_actor
        .delete(
            WritePriority::High,
            TableName::Sessions,
            vec!["device_id"],
            vec![SqlValue::text(id.to_string())],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}
