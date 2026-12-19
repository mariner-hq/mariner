//! Repository functions for smart playlists.
//!
//! Evaluation lives in the shared browse-query engine, not here: a playlist
//! stores the same `FilterNode` + sort-key list a live browse sends, so this
//! module is pure persistence.

use super::model::{NewSmartPlaylist, SmartPlaylist};
use crate::models::browse_query::{FilterNode, SortKeys};
use crate::models::error::ModelError;
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WriteCommand};
use crate::{SmartPlaylistId, UserId};
use sqlx::SqlitePool;
use sqlx::types::Json;
use tokio::sync::oneshot;

/// Serialize a filter tree for its `rules` TEXT column; `None` stores JSON
/// `null`, the match-everything playlist.
fn rules_json(rules: Option<&FilterNode>) -> Result<String, ModelError> {
    serde_json::to_string(&rules).map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Insert a new smart playlist and return the full row.
pub async fn insert(
    write_actor: &WriteActorHandle,
    new: &NewSmartPlaylist,
) -> Result<SmartPlaylist, ModelError> {
    let id = SmartPlaylistId::new();
    let sorts = new.sorts().map(ToString::to_string);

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
                SqlValue::text(rules_json(new.rules())?),
                SqlValue::opt_text(sorts.as_deref()),
                SqlValue::integer(new.created_at()),
                SqlValue::integer(new.updated_at()),
            ],
            reply: tx,
        })
        .await
        .map_err(ModelError::from)?;
    rx.await
        .map_err(|_| ModelError::WriteUnavailable("write actor stopped".to_string()))?
        .map_err(ModelError::from)?;

    Ok(SmartPlaylist {
        id,
        owner_user_id: new.owner_user_id(),
        name: new.name().to_owned(),
        rules: Json(new.rules().cloned()),
        sorts: new.sorts().cloned(),
        created_at: new.created_at(),
        updated_at: new.updated_at(),
    })
}

/// Find a smart playlist by its id.
pub async fn find_by_id(
    pool: &SqlitePool,
    id: SmartPlaylistId,
) -> Result<SmartPlaylist, ModelError> {
    sqlx::query_as!(
        SmartPlaylist,
        "SELECT id AS \"id!: SmartPlaylistId\", \
                owner_user_id AS \"owner_user_id!: UserId\", \
                name AS \"name!: String\", \
                rules AS \"rules!: Json<Option<FilterNode>>\", \
                sorts AS \"sorts?: SortKeys\", \
                created_at AS \"created_at!: i64\", \
                updated_at AS \"updated_at!: i64\" \
         FROM smart_playlists WHERE id = ?1",
        &id
    )
    .fetch_optional(pool)
    .await
    .map_err(ModelError::from)?
    .ok_or_else(|| ModelError::SmartPlaylistNotFound(id.to_string()))
}

/// Find all smart playlists owned by a user, newest first. Creations within the
/// same second fall back to an arbitrary UUID order.
pub async fn find_by_owner_id(
    pool: &SqlitePool,
    owner_user_id: UserId,
) -> Result<Vec<SmartPlaylist>, ModelError> {
    sqlx::query_as!(
        SmartPlaylist,
        "SELECT id AS \"id!: SmartPlaylistId\", \
                owner_user_id AS \"owner_user_id!: UserId\", \
                name AS \"name!: String\", \
                rules AS \"rules!: Json<Option<FilterNode>>\", \
                sorts AS \"sorts?: SortKeys\", \
                created_at AS \"created_at!: i64\", \
                updated_at AS \"updated_at!: i64\" \
         FROM smart_playlists WHERE owner_user_id = ?1 \
         ORDER BY created_at DESC, id DESC",
        owner_user_id
    )
    .fetch_all(pool)
    .await
    .map_err(ModelError::from)
}

/// Replace a playlist's name, rules, and sort keys in place (full replace —
/// the PUT semantics of the API layer).
pub async fn update(
    pool: &SqlitePool,
    write_actor: &WriteActorHandle,
    id: SmartPlaylistId,
    name: &str,
    rules: Option<&FilterNode>,
    sorts: Option<&SortKeys>,
    updated_at: i64,
) -> Result<SmartPlaylist, ModelError> {
    let sorts = sorts.map(ToString::to_string);
    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::GenericUpdate {
            table: TableName::SmartPlaylists,
            set_columns: vec!["name", "rules", "sorts", "updated_at"],
            set_values: vec![
                SqlValue::text(name),
                SqlValue::text(rules_json(rules)?),
                SqlValue::opt_text(sorts.as_deref()),
                SqlValue::integer(updated_at),
            ],
            filter_columns: vec!["id"],
            filter_values: vec![SqlValue::text(id.to_string())],
            reply: tx,
        })
        .await
        .map_err(ModelError::from)?;
    let rows = rx
        .await
        .map_err(|_| ModelError::WriteUnavailable("write actor stopped".to_string()))?
        .map_err(ModelError::from)?;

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
        .await
        .map_err(ModelError::from)?;
    let rows = rx
        .await
        .map_err(|_| ModelError::WriteUnavailable("write actor stopped".to_string()))?
        .map_err(ModelError::from)?;

    if rows == 0 {
        return Err(ModelError::SmartPlaylistNotFound(id.to_string()));
    }
    Ok(())
}
