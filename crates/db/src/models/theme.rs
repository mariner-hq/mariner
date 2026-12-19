//! Theme packages and the active-theme pointer.
//!
//! Built-in packages are embedded in the binary and never stored here; this
//! table holds uploaded manifests and the single server-wide selection.

use crate::models::error::ModelError;
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WritePriority};
use sqlx::Sqlite;

/// Fallback when the singleton state row is missing (first boot / old DB).
pub fn default_active_theme_id() -> &'static str {
    mariner_types::theme_contract::default_theme_id()
}

/// One uploaded theme package.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct ThemeRow {
    pub id: String,
    /// The validated, normalized manifest exactly as the registry parses it.
    pub manifest_json: String,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Fields for an upload/update.
#[derive(Debug, Clone)]
pub struct NewThemeRow {
    pub id: String,
    pub manifest_json: String,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Every uploaded package, oldest first.
pub async fn find_all(
    executor: impl sqlx::Executor<'_, Database = Sqlite>,
) -> Result<Vec<ThemeRow>, ModelError> {
    sqlx::query_as!(
        ThemeRow,
        "SELECT id AS \"id!: String\", \
                manifest_json AS \"manifest_json!: String\", \
                created_at AS \"created_at!: i64\", \
                updated_at AS \"updated_at!: i64\" \
         FROM themes ORDER BY created_at ASC, id ASC",
    )
    .fetch_all(executor)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// The active theme id (`mariner-dark` when the state row is missing).
pub async fn active_id(
    executor: impl sqlx::Executor<'_, Database = Sqlite>,
) -> Result<String, ModelError> {
    let row = sqlx::query_scalar!(
        "SELECT active_theme_id AS \"active_theme_id!: String\" \
         FROM theme_state WHERE id = 'active'",
    )
    .fetch_optional(executor)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.unwrap_or_else(|| default_active_theme_id().to_owned()))
}

/// Whether the theming engine is enabled (`true` when the state row is missing).
pub async fn engine_enabled(
    executor: impl sqlx::Executor<'_, Database = Sqlite>,
) -> Result<bool, ModelError> {
    let row = sqlx::query_scalar!(
        "SELECT enabled AS \"enabled!: i64\" FROM theme_state WHERE id = 'active'",
    )
    .fetch_optional(executor)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.map(|enabled| enabled != 0).unwrap_or(true))
}

/// Toggle the engine kill switch.
pub async fn set_engine_enabled(
    write_actor: &WriteActorHandle,
    enabled: bool,
    now: i64,
) -> Result<(), ModelError> {
    let rows = write_actor
        .update(
            WritePriority::High,
            TableName::ThemeState,
            vec!["enabled", "updated_at"],
            vec![
                SqlValue::integer(if enabled { 1 } else { 0 }),
                SqlValue::integer(now),
            ],
            vec!["id"],
            vec![SqlValue::text("active")],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    if rows == 0 {
        // State row missing: insert the singleton with the default active id.
        write_actor
            .upsert(
                WritePriority::High,
                TableName::ThemeState,
                vec!["id", "active_theme_id", "enabled", "updated_at"],
                vec![
                    SqlValue::text("active"),
                    SqlValue::text(default_active_theme_id()),
                    SqlValue::integer(if enabled { 1 } else { 0 }),
                    SqlValue::integer(now),
                ],
                vec!["id"],
                vec!["active_theme_id", "enabled", "updated_at"],
            )
            .await
            .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    }
    Ok(())
}

/// Insert a new upload or replace an existing one with the same id.
pub async fn upsert(write_actor: &WriteActorHandle, theme: &NewThemeRow) -> Result<(), ModelError> {
    write_actor
        .upsert(
            WritePriority::High,
            TableName::Themes,
            vec!["id", "manifest_json", "created_at", "updated_at"],
            vec![
                SqlValue::text(&theme.id),
                SqlValue::text(&theme.manifest_json),
                SqlValue::integer(theme.created_at),
                SqlValue::integer(theme.updated_at),
            ],
            vec!["id"],
            vec!["manifest_json", "updated_at"],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}

/// Delete one uploaded package. Returns false when the id was not present.
pub async fn delete(write_actor: &WriteActorHandle, id: &str) -> Result<bool, ModelError> {
    let rows = write_actor
        .delete(
            WritePriority::High,
            TableName::Themes,
            vec!["id"],
            vec![SqlValue::text(id)],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(rows > 0)
}

/// Point the singleton state row at `id`.
pub async fn set_active(
    write_actor: &WriteActorHandle,
    id: &str,
    now: i64,
) -> Result<(), ModelError> {
    write_actor
        .upsert(
            WritePriority::High,
            TableName::ThemeState,
            vec!["id", "active_theme_id", "updated_at"],
            vec![
                SqlValue::text("active"),
                SqlValue::text(id),
                SqlValue::integer(now),
            ],
            vec!["id"],
            vec!["active_theme_id", "updated_at"],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}
