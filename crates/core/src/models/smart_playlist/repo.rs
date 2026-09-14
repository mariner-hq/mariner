//! Repository functions for smart playlists.
//!
//! Evaluation lives in the browse-query engine
//! ([`crate::services::browse::BrowseService::query_entries`]) — a playlist
//! stores the same `FilterNode` + sort-token list a live browse sends, so this
//! module is pure persistence.

use super::model::{NewSmartPlaylist, SmartPlaylist};
use crate::domain::{SmartPlaylistId, UserId};
use crate::models::error::ModelError;
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WriteCommand};
use sqlx::SqlitePool;
use tokio::sync::oneshot;

/// Insert a new smart playlist and return the full row.
pub async fn insert(
    write_actor: &WriteActorHandle,
    new: &NewSmartPlaylist,
) -> Result<SmartPlaylist, ModelError> {
    let id = SmartPlaylistId::new();

    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::GenericInsert {
            table: TableName::SmartPlaylists,
            columns: vec![
                "id",
                "owner_user_id",
                "name",
                "rules",
                "sorts",
                "created_at",
                "updated_at",
            ],
            values: vec![
                SqlValue::text(id.to_string()),
                SqlValue::text(new.owner_user_id().to_string()),
                SqlValue::text(new.name()),
                SqlValue::text(new.rules().0.to_string()),
                SqlValue::opt_text(new.sorts()),
                SqlValue::integer(new.created_at()),
                SqlValue::integer(new.updated_at()),
            ],
            reply: tx,
        })
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    rx.await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(SmartPlaylist {
        id,
        owner_user_id: new.owner_user_id(),
        name: new.name().to_owned(),
        rules: new.rules().clone(),
        sorts: new.sorts().map(str::to_owned),
        created_at: new.created_at(),
        updated_at: new.updated_at(),
    })
}

/// Find a smart playlist by its id.
pub async fn find_by_id(
    pool: &SqlitePool,
    id: SmartPlaylistId,
) -> Result<SmartPlaylist, ModelError> {
    sqlx::query_as::<_, SmartPlaylist>(
        "SELECT id, owner_user_id, name, rules, sorts, created_at, updated_at \
             FROM smart_playlists WHERE id = ?1",
    )
    .bind(&id)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?
    .ok_or_else(|| ModelError::SmartPlaylistNotFound(id.to_string()))
}

/// Find all smart playlists owned by a user, newest first.
///
/// Playlists created within the same second are ordered by their (arbitrary)
/// UUID — the relative order of same-second creations is unspecified.
pub async fn find_by_owner_id(
    pool: &SqlitePool,
    owner_user_id: UserId,
) -> Result<Vec<SmartPlaylist>, ModelError> {
    sqlx::query_as::<_, SmartPlaylist>(
        "SELECT id, owner_user_id, name, rules, sorts, created_at, updated_at \
             FROM smart_playlists WHERE owner_user_id = ?1 \
             ORDER BY created_at DESC, id DESC",
    )
    .bind(owner_user_id)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Replace a playlist's name, rules, and sort keys in place (full replace —
/// the PUT semantics of the API layer).
pub async fn update(
    pool: &SqlitePool,
    write_actor: &WriteActorHandle,
    id: SmartPlaylistId,
    name: &str,
    rules: &serde_json::Value,
    sorts: Option<&str>,
    updated_at: i64,
) -> Result<SmartPlaylist, ModelError> {
    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::GenericUpdate {
            table: TableName::SmartPlaylists,
            set_columns: vec!["name", "rules", "sorts", "updated_at"],
            set_values: vec![
                SqlValue::text(name),
                SqlValue::text(rules.to_string()),
                SqlValue::opt_text(sorts),
                SqlValue::integer(updated_at),
            ],
            filter_columns: vec!["id"],
            filter_values: vec![SqlValue::text(id.to_string())],
            reply: tx,
        })
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    let rows = rx
        .await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    if rows == 0 {
        return Err(ModelError::SmartPlaylistNotFound(id.to_string()));
    }

    // Read back the updated row — the actor returns rows_affected, not the row.
    find_by_id(pool, id).await
}

/// Delete a smart playlist. Returns `SmartPlaylistNotFound` if it does not exist.
pub async fn delete(write_actor: &WriteActorHandle, id: SmartPlaylistId) -> Result<(), ModelError> {
    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::GenericDelete {
            table: TableName::SmartPlaylists,
            filter_columns: vec!["id"],
            filter_values: vec![SqlValue::text(id.to_string())],
            reply: tx,
        })
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    let rows = rx
        .await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    if rows == 0 {
        return Err(ModelError::SmartPlaylistNotFound(id.to_string()));
    }
    Ok(())
}
