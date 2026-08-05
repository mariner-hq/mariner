//! Repository functions for the `webhook_configs` table (ADR-014).
//!
//! All typed async functions that touch this table live here — callers
//! (services, handlers) never write SQL directly.

use super::model::{NewWebhookConfig, WebhookConfig};
use crate::models::error::ModelError;
use sqlx::Sqlite;

/// Insert a new webhook config.
pub async fn insert(
    executor: impl sqlx::Executor<'_, Database = Sqlite>,
    config: &NewWebhookConfig,
) -> Result<WebhookConfig, ModelError> {
    sqlx::query_as::<_, WebhookConfig>(
        "INSERT INTO webhook_configs (id, url, event_types, created_by, created_at, enabled)
         VALUES (?1, ?2, ?3, ?4, ?5, 1)
         RETURNING id, url, event_types, created_by, created_at, enabled",
    )
    .bind(&config.id)
    .bind(&config.url)
    .bind(&config.event_types)
    .bind(&config.created_by)
    .bind(config.created_at)
    .fetch_one(executor)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find a config by id.
pub async fn find_by_id(
    executor: impl sqlx::Executor<'_, Database = Sqlite>,
    id: crate::WebhookConfigId,
) -> Result<WebhookConfig, ModelError> {
    sqlx::query_as::<_, WebhookConfig>(
        "SELECT id, url, event_types, created_by, created_at, enabled
         FROM webhook_configs WHERE id = ?1",
    )
    .bind(&id)
    .fetch_optional(executor)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?
    .ok_or(ModelError::WebhookConfigNotFound(id.to_string()))
}

/// List all configs, newest first.
pub async fn find_all(
    executor: impl sqlx::Executor<'_, Database = Sqlite>,
) -> Result<Vec<WebhookConfig>, ModelError> {
    sqlx::query_as::<_, WebhookConfig>(
        "SELECT id, url, event_types, created_by, created_at, enabled
         FROM webhook_configs ORDER BY created_at DESC, id DESC",
    )
    .fetch_all(executor)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find enabled configs whose event_types include `event_name`.
///
/// The JSON filter runs in Rust after fetching enabled rows — the table is
/// admin-sized (a handful of rows), so a SQL `json_each` join would be
/// premature complexity for no measurable gain.
pub async fn find_enabled_for_event(
    executor: impl sqlx::Executor<'_, Database = Sqlite>,
    event_name: &str,
) -> Result<Vec<WebhookConfig>, ModelError> {
    let enabled = sqlx::query_as::<_, WebhookConfig>(
        "SELECT id, url, event_types, created_by, created_at, enabled
         FROM webhook_configs WHERE enabled = 1",
    )
    .fetch_all(executor)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(enabled
        .into_iter()
        .filter(|c| c.parsed_event_types().iter().any(|t| t == event_name))
        .collect())
}

/// Delete a config by id (returns true if a row was deleted).
pub async fn delete_by_id(
    executor: impl sqlx::Executor<'_, Database = Sqlite>,
    id: crate::WebhookConfigId,
) -> Result<bool, ModelError> {
    let result = sqlx::query("DELETE FROM webhook_configs WHERE id = ?1")
        .bind(&id)
        .execute(executor)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(result.rows_affected() > 0)
}
