//! Theme packages and the active-theme pointer.
//!
//! Built-in packages are embedded in the binary and never stored here; this
//! table holds uploaded manifests and the single server-wide selection.

use crate::models::error::ModelError;
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WritePriority};
use sqlx::Sqlite;

/// Fallback when the singleton state row is missing (first boot / old DB).
pub const DEFAULT_ACTIVE_THEME_ID: &str = "mariner-dark";

/// One uploaded theme package.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct ThemeRow {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    /// The validated, normalized manifest exactly as the registry parses it.
    pub manifest_json: String,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Fields for an upload/update.
#[derive(Debug, Clone)]
pub struct NewThemeRow {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub manifest_json: String,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Every uploaded package, oldest first.
pub async fn find_all(
    executor: impl sqlx::Executor<'_, Database = Sqlite>,
) -> Result<Vec<ThemeRow>, ModelError> {
    sqlx::query_as::<_, ThemeRow>(
        "SELECT id, name, description, manifest_json, created_at, updated_at
         FROM themes ORDER BY created_at ASC, id ASC",
    )
    .fetch_all(executor)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// One uploaded package by id.
pub async fn find_by_id(
    executor: impl sqlx::Executor<'_, Database = Sqlite>,
    id: &str,
) -> Result<Option<ThemeRow>, ModelError> {
    sqlx::query_as::<_, ThemeRow>(
        "SELECT id, name, description, manifest_json, created_at, updated_at
         FROM themes WHERE id = ?1",
    )
    .bind(id)
    .fetch_optional(executor)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// The active theme id (`mariner-dark` when the state row is missing).
pub async fn active_id(
    executor: impl sqlx::Executor<'_, Database = Sqlite>,
) -> Result<String, ModelError> {
    let row: Option<(String,)> =
        sqlx::query_as("SELECT active_theme_id FROM theme_state WHERE id = 'active'")
            .fetch_optional(executor)
            .await
            .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row
        .map(|(id,)| id)
        .unwrap_or_else(|| DEFAULT_ACTIVE_THEME_ID.to_owned()))
}

/// Insert a new upload or replace an existing one with the same id.
pub async fn upsert(write_actor: &WriteActorHandle, theme: &NewThemeRow) -> Result<(), ModelError> {
    let description = theme
        .description
        .as_deref()
        .map_or(SqlValue::Null, SqlValue::text);
    write_actor
        .upsert(
            WritePriority::High,
            TableName::Themes,
            vec![
                "id",
                "name",
                "description",
                "manifest_json",
                "created_at",
                "updated_at",
            ],
            vec![
                SqlValue::text(&theme.id),
                SqlValue::text(&theme.name),
                description,
                SqlValue::text(&theme.manifest_json),
                SqlValue::integer(theme.created_at),
                SqlValue::integer(theme.updated_at),
            ],
            vec!["id"],
            vec!["name", "description", "manifest_json", "updated_at"],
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
