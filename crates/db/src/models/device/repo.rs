//! Device repository — typed access to the `devices` table.

use super::model::{Device, DeviceWithCounts, DeviceWithUser, NewDevice};
use crate::models::error::ModelError;
use crate::token::TokenHash;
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
    let token_hash = TokenHash::from_raw(&new.token);
    vec![
        SqlValue::text(new.id.to_string()),
        SqlValue::text(new.user_id.to_string()),
        SqlValue::text(token_hash.as_str()),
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

pub async fn insert(write_actor: &WriteActorHandle, new: &NewDevice) -> Result<Device, ModelError> {
    write_actor
        .insert(
            WritePriority::High,
            TableName::Devices,
            INSERT_COLUMNS.to_vec(),
            insert_values(new),
        )
        .await
        .map_err(ModelError::from)?;

    Ok(Device {
        id: new.id.clone(),
        user_id: new.user_id.clone(),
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

pub async fn find_by_id(pool: &SqlitePool, id: &DeviceId) -> Result<Option<Device>, ModelError> {
    sqlx::query_as!(
        Device,
        "SELECT id AS \"id!: DeviceId\", user_id AS \"user_id!: UserId\", \
                kind AS \"kind!: String\", label AS \"label?: String\", \
                name AS \"name?: String\", platform AS \"platform?: String\", \
                browser AS \"browser?: String\", model AS \"model?: String\", \
                first_seen_at AS \"first_seen_at!: i64\", \
                last_seen_at AS \"last_seen_at!: i64\", \
                merged_into_id AS \"merged_into_id?: DeviceId\", \
                created_at AS \"created_at!: i64\", updated_at AS \"updated_at!: i64\" \
         FROM devices WHERE id = ?1",
        id.to_string()
    )
    .fetch_optional(pool)
    .await
    .map_err(ModelError::from)
}

/// Scoped to the account: a token from another account mints a fresh device
/// rather than leaking across.
pub async fn find_by_token_for_user(
    pool: &SqlitePool,
    user_id: &UserId,
    token: &str,
) -> Result<Option<Device>, ModelError> {
    let token_hash = TokenHash::from_raw(token);
    sqlx::query_as!(
        Device,
        "SELECT id AS \"id!: DeviceId\", user_id AS \"user_id!: UserId\", \
                kind AS \"kind!: String\", label AS \"label?: String\", \
                name AS \"name?: String\", platform AS \"platform?: String\", \
                browser AS \"browser?: String\", model AS \"model?: String\", \
                first_seen_at AS \"first_seen_at!: i64\", \
                last_seen_at AS \"last_seen_at!: i64\", \
                merged_into_id AS \"merged_into_id?: DeviceId\", \
                created_at AS \"created_at!: i64\", updated_at AS \"updated_at!: i64\" \
         FROM devices WHERE user_id = ?1 AND token = ?2",
        user_id.to_string(),
        token_hash.as_str()
    )
    .fetch_optional(pool)
    .await
    .map_err(ModelError::from)
}

pub async fn list_for_user(
    pool: &SqlitePool,
    user_id: &UserId,
) -> Result<Vec<DeviceWithCounts>, ModelError> {
    sqlx::query_as!(
        DeviceWithCounts,
        "SELECT d.id AS \"id!: DeviceId\", d.user_id AS \"user_id!: UserId\", \
                d.kind AS \"kind!: String\", d.label AS \"label?: String\", \
                d.name AS \"name?: String\", d.platform AS \"platform?: String\", \
                d.browser AS \"browser?: String\", d.model AS \"model?: String\", \
                d.first_seen_at AS \"first_seen_at!: i64\", \
                d.last_seen_at AS \"last_seen_at!: i64\", \
                COUNT(s.id) AS \"session_count!: i64\", \
                COALESCE(SUM(CASE WHEN s.expires_at > unixepoch() THEN 1 ELSE 0 END), 0) \
                    AS \"active_session_count!: i64\" \
         FROM devices d \
         LEFT JOIN sessions s ON s.device_id = d.id \
         WHERE d.user_id = ?1 AND d.merged_into_id IS NULL \
         GROUP BY d.id \
         ORDER BY d.last_seen_at DESC",
        user_id.to_string()
    )
    .fetch_all(pool)
    .await
    .map_err(ModelError::from)
}

pub async fn list_all(pool: &SqlitePool) -> Result<Vec<DeviceWithUser>, ModelError> {
    sqlx::query_as!(
        DeviceWithUser,
        "SELECT d.id AS \"id!: DeviceId\", d.user_id AS \"user_id!: UserId\", \
                u.username AS \"username!: String\", \
                u.display_name AS \"display_name?: String\", \
                d.kind AS \"kind!: String\", d.label AS \"label?: String\", \
                d.name AS \"name?: String\", d.platform AS \"platform?: String\", \
                d.browser AS \"browser?: String\", d.model AS \"model?: String\", \
                d.first_seen_at AS \"first_seen_at!: i64\", \
                d.last_seen_at AS \"last_seen_at!: i64\", \
                COUNT(s.id) AS \"session_count!: i64\", \
                COALESCE(SUM(CASE WHEN s.expires_at > unixepoch() THEN 1 ELSE 0 END), 0) \
                    AS \"active_session_count!: i64\" \
         FROM devices d JOIN users u ON u.id = d.user_id \
         LEFT JOIN sessions s ON s.device_id = d.id \
         WHERE d.merged_into_id IS NULL \
         GROUP BY d.id \
         ORDER BY d.last_seen_at DESC"
    )
    .fetch_all(pool)
    .await
    .map_err(ModelError::from)
}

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
        .map_err(ModelError::from)?;
    Ok(())
}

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
        .map_err(ModelError::from)?;
    Ok(())
}

/// Re-points the source's sessions at the target and flattens any device already
/// merged into the source (so a chain never outlives the merge), then marks the
/// source merged: it disappears from the list but its history survives. Both must
/// belong to the same account — the caller enforces that.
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
        .await
        .map_err(ModelError::from)?;
    rx.await
        .map_err(|_| ModelError::WriteUnavailable("write actor stopped".to_string()))?
        .map_err(ModelError::from)?;
    Ok(())
}

/// Sessions keep their history; the FK (`ON DELETE SET NULL`) nulls their
/// `device_id`.
pub async fn delete(write_actor: &WriteActorHandle, id: &DeviceId) -> Result<(), ModelError> {
    write_actor
        .delete(
            WritePriority::High,
            TableName::Devices,
            vec!["id"],
            vec![SqlValue::text(id.to_string())],
        )
        .await
        .map_err(ModelError::from)?;
    Ok(())
}

/// The session delete and the device delete share one command, so a partial
/// failure can never leave an emptied device behind. Returns the sessions
/// removed.
pub async fn revoke(write_actor: &WriteActorHandle, id: &DeviceId) -> Result<u64, ModelError> {
    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::RevokeDevice {
            id: id.clone(),
            reply: tx,
        })
        .await
        .map_err(ModelError::from)?;
    rx.await
        .map_err(|_| ModelError::WriteUnavailable("write actor stopped".to_string()))?
        .map_err(ModelError::from)
}
