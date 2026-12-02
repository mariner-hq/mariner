//! Repository functions for the `webhook_configs` table.
//!
//! All typed async functions that touch this table live here — callers
//! (services, handlers) never write SQL directly.

use super::model::{NewWebhookConfig, WebhookConfig};
use crate::models::error::ModelError;
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WriteCommand};
use sqlx::Sqlite;
use tokio::sync::oneshot;

/// Insert a new webhook config.
pub async fn insert(
    write_actor: &WriteActorHandle,
    config: &NewWebhookConfig,
) -> Result<WebhookConfig, ModelError> {
    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::GenericInsert {
            table: TableName::WebhookConfigs,
            columns: vec![
                "id",
                "url",
                "event_types",
                "created_by",
                "created_at",
                "enabled",
            ],
            values: vec![
                SqlValue::text(config.id.to_string()),
                SqlValue::text(&config.url),
                SqlValue::text(&config.event_types),
                SqlValue::text(config.created_by.to_string()),
                SqlValue::integer(config.created_at),
                SqlValue::integer(1),
            ],
            reply: tx,
        })
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    rx.await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(WebhookConfig {
        id: config.id.clone(),
        url: config.url.clone(),
        event_types: config.event_types.clone(),
        created_by: config.created_by.clone(),
        created_at: config.created_at,
        enabled: true,
    })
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
    write_actor: &WriteActorHandle,
    id: crate::WebhookConfigId,
) -> Result<bool, ModelError> {
    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::GenericDelete {
            table: TableName::WebhookConfigs,
            filter_columns: vec!["id"],
            filter_values: vec![SqlValue::text(id.to_string())],
            reply: tx,
        })
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    let rows = rx
        .await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(rows > 0)
}

/// Whether any webhook config is currently enabled — the subscriber's cheap
/// cache refresh (the table is admin-sized).
pub async fn has_enabled(
    executor: impl sqlx::Executor<'_, Database = Sqlite>,
) -> Result<bool, ModelError> {
    let row: (bool,) =
        sqlx::query_as("SELECT EXISTS(SELECT 1 FROM webhook_configs WHERE enabled = 1)")
            .fetch_one(executor)
            .await
            .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.0)
}
