//! App-setting model — the DB-override layer of the configuration system.
//!
//! One row per editable setting. Writes go through the WriteActor's generic
//! commands (upsert conflicts on `key`); reads are plain pool queries.

use crate::models::error::ModelError;
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WriteCommand};
use sqlx::SqlitePool;
use tokio::sync::oneshot;

/// A persisted runtime config override.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppSetting {
    pub key: String,
    pub value: String,
    pub updated_at: i64,
}

/// Every persisted override.
pub async fn find_all(pool: &SqlitePool) -> Result<Vec<AppSetting>, ModelError> {
    sqlx::query_as!(
        AppSettingRow,
        "SELECT key AS \"key!: String\", \
                value AS \"value!: String\", \
                updated_at AS \"updated_at!: i64\" \
         FROM app_settings"
    )
    .fetch_all(pool)
    .await
    .map_err(ModelError::from)
    .map(|rows| rows.into_iter().map(Into::into).collect())
}

/// A single override, if present.
pub async fn find_by_key(pool: &SqlitePool, key: &str) -> Result<Option<AppSetting>, ModelError> {
    sqlx::query_as!(
        AppSettingRow,
        "SELECT key AS \"key!: String\", \
                value AS \"value!: String\", \
                updated_at AS \"updated_at!: i64\" \
         FROM app_settings WHERE key = ?1",
        key
    )
    .fetch_optional(pool)
    .await
    .map_err(ModelError::from)
    .map(|row| row.map(Into::into))
}

/// Insert or replace an override (conflicts on `key`).
pub async fn upsert(
    write_actor: &WriteActorHandle,
    key: &str,
    value: &str,
    updated_at: i64,
) -> Result<(), ModelError> {
    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::GenericUpsert {
            table: TableName::AppSettings,
            columns: vec!["key", "value", "updated_at"],
            values: vec![
                SqlValue::text(key),
                SqlValue::text(value),
                SqlValue::integer(updated_at),
            ],
            conflict_columns: vec!["key"],
            update_columns: vec!["value", "updated_at"],
            reply: tx,
        })
        .await
        .map_err(ModelError::from)?;
    rx.await
        .map_err(|_| ModelError::WriteUnavailable("write actor stopped".to_string()))?
        .map_err(ModelError::from)?;
    Ok(())
}

/// Delete an override. Idempotent — `Ok()` whether or not a row existed.
pub async fn delete(write_actor: &WriteActorHandle, key: &str) -> Result<(), ModelError> {
    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::GenericDelete {
            table: TableName::AppSettings,
            filter_columns: vec!["key"],
            filter_values: vec![SqlValue::text(key)],
            reply: tx,
        })
        .await
        .map_err(ModelError::from)?;
    rx.await
        .map_err(|_| ModelError::WriteUnavailable("write actor stopped".to_string()))?
        .map_err(ModelError::from)?;
    Ok(())
}

#[derive(Debug, sqlx::FromRow)]
struct AppSettingRow {
    key: String,
    value: String,
    updated_at: i64,
}

impl From<AppSettingRow> for AppSetting {
    fn from(r: AppSettingRow) -> Self {
        AppSetting {
            key: r.key,
            value: r.value,
            updated_at: r.updated_at,
        }
    }
}
