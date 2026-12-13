use super::model::MediaProbeState;
use crate::ItemId;
use crate::models::error::ModelError;
use crate::write_actor::{WriteActorHandle, WriteCommand};
use sqlx::SqlitePool;
use std::collections::HashMap;

/// The verdict row, absent until the first attempt completes.
pub async fn find_by_media_item_id(
    pool: &SqlitePool,
    media_item_id: ItemId,
) -> Result<Option<MediaProbeState>, ModelError> {
    sqlx::query_as::<_, MediaProbeState>(
        "SELECT media_item_id, state, last_error, attempt_count, source_mtime, \
                source_size, probe_version, checked_at, created_at, updated_at \
         FROM media_probe_state WHERE media_item_id = ?1",
    )
    .bind(media_item_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Verdict rows for a whole scan candidate set, keyed by item.
pub async fn find_for_items_batch(
    pool: &SqlitePool,
    media_item_ids: &[ItemId],
) -> Result<HashMap<ItemId, MediaProbeState>, ModelError> {
    if media_item_ids.is_empty() {
        return Ok(HashMap::new());
    }

    const CHUNK: usize = 500;
    let mut by_item = HashMap::with_capacity(media_item_ids.len());
    for chunk in media_item_ids.chunks(CHUNK) {
        let mut builder = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
            "SELECT media_item_id, state, last_error, attempt_count, source_mtime, \
                    source_size, probe_version, checked_at, created_at, updated_at \
             FROM media_probe_state WHERE media_item_id IN (",
        );
        let mut separated = builder.separated(", ");
        for id in chunk {
            separated.push_bind(id.clone());
        }
        separated.push_unseparated(")");
        let rows = builder
            .build_query_as::<MediaProbeState>()
            .fetch_all(pool)
            .await
            .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
        for row in rows {
            by_item.insert(row.media_item_id.clone(), row);
        }
    }
    Ok(by_item)
}

/// Record a failed attempt; the actor bumps the count only for an unchanged
/// source version.
pub async fn record_probe_failure(
    pool: &SqlitePool,
    write_actor: &WriteActorHandle,
    media_item_id: ItemId,
    source_mtime: i64,
    source_size: i64,
    probe_version: i64,
    error: &str,
) -> Result<MediaProbeState, ModelError> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    write_actor
        .send_low(WriteCommand::RecordProbeFailure {
            item_id: media_item_id.clone(),
            source_mtime,
            source_size,
            probe_version,
            error: error.to_owned(),
            reply: tx,
        })
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    rx.await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    find_by_media_item_id(pool, media_item_id)
        .await?
        .ok_or_else(|| ModelError::MediaItemNotFound("probe state row missing".to_string()))
}
