//! Duplicate-resolution model — one row per resolved duplicate group.

use crate::DuplicateResolutionId;
use crate::models::error::ModelError;
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WriteCommand};
use sqlx::SqlitePool;
use tokio::sync::oneshot;

/// A resolved duplicate group. `group_key` is the canonical identity of the
/// detected group; `action` is `acknowledge` (keep everything) or `remove`
/// (members were deleted from the DB — files stay on disk).
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct DuplicateResolution {
    pub id: DuplicateResolutionId,
    pub group_key: String,
    pub action: String,
    /// Username of the admin who resolved it (display-only), when known.
    pub resolved_by: Option<String>,
    pub resolved_at: i64,
}

/// The two allowed resolution actions — a closed vocabulary, not a free string.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DuplicateAction {
    /// Keep every member; just stop flagging the group.
    Acknowledge,
    /// Delete the selected members, then stop flagging the group.
    Remove,
}

impl DuplicateAction {
    pub fn as_str(self) -> &'static str {
        match self {
            DuplicateAction::Acknowledge => "acknowledge",
            DuplicateAction::Remove => "remove",
        }
    }
}

/// A single resolution by its group key, if present.
pub async fn find_by_group_key(
    pool: &SqlitePool,
    group_key: &str,
) -> Result<Option<DuplicateResolution>, ModelError> {
    sqlx::query_as!(
        DuplicateResolution,
        "SELECT id AS \"id!: DuplicateResolutionId\", \
                group_key AS \"group_key!: String\", \
                action AS \"action!: String\", \
                resolved_by AS \"resolved_by?: String\", \
                resolved_at AS \"resolved_at!: i64\" \
         FROM duplicate_resolutions WHERE group_key = ?1",
        group_key
    )
    .fetch_optional(pool)
    .await
    .map_err(ModelError::from)
}

/// The newest `limit` resolutions, newest first — a bounded undo list so the
/// admin page never materializes an unbounded history.
pub async fn find_all_limited(
    pool: &SqlitePool,
    limit: i64,
) -> Result<Vec<DuplicateResolution>, ModelError> {
    sqlx::query_as!(
        DuplicateResolution,
        "SELECT id AS \"id!: DuplicateResolutionId\", \
                group_key AS \"group_key!: String\", \
                action AS \"action!: String\", \
                resolved_by AS \"resolved_by?: String\", \
                resolved_at AS \"resolved_at!: i64\" \
         FROM duplicate_resolutions ORDER BY resolved_at DESC, id DESC LIMIT ?1",
        limit
    )
    .fetch_all(pool)
    .await
    .map_err(ModelError::from)
}

/// Insert or update the resolution for a group key (re-resolving overwrites).
pub async fn upsert(
    write_actor: &WriteActorHandle,
    resolution: &DuplicateResolution,
) -> Result<(), ModelError> {
    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::GenericUpsert {
            table: TableName::DuplicateResolutions,
            columns: vec!["id", "group_key", "action", "resolved_by", "resolved_at"],
            values: vec![
                SqlValue::text(resolution.id.to_string()),
                SqlValue::text(&resolution.group_key),
                SqlValue::text(&resolution.action),
                SqlValue::opt_text(resolution.resolved_by.as_deref()),
                SqlValue::integer(resolution.resolved_at),
            ],
            conflict_columns: vec!["group_key"],
            update_columns: vec!["action", "resolved_by", "resolved_at"],
            reply: tx,
        })
        .await
        .map_err(ModelError::from)?;
    rx.await
        .map_err(|_| ModelError::WriteUnavailable("write actor stopped".to_string()))?
        .map_err(ModelError::from)?;
    Ok(())
}

/// Undo a resolution. Idempotent — `Ok()` whether or not the row existed.
pub async fn delete_by_group_key(
    write_actor: &WriteActorHandle,
    group_key: &str,
) -> Result<(), ModelError> {
    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::GenericDelete {
            table: TableName::DuplicateResolutions,
            filter_columns: vec!["group_key"],
            filter_values: vec![SqlValue::text(group_key)],
            reply: tx,
        })
        .await
        .map_err(ModelError::from)?;
    rx.await
        .map_err(|_| ModelError::WriteUnavailable("write actor stopped".to_string()))?
        .map_err(ModelError::from)?;
    Ok(())
}
