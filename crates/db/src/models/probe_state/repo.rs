use super::model::{MediaProbeState, ProbeState};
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
    sqlx::query_as!(
        MediaProbeState,
        "SELECT media_item_id AS \"media_item_id!: ItemId\", \
                state AS \"state!: ProbeState\", \
                last_error AS \"last_error?: String\", \
                attempt_count AS \"attempt_count!: i64\", \
                source_mtime AS \"source_mtime!: i64\", \
                source_size AS \"source_size!: i64\", \
                probe_version AS \"probe_version!: i64\", \
                checked_at AS \"checked_at!: i64\", \
                created_at AS \"created_at!: i64\", \
                updated_at AS \"updated_at!: i64\" \
         FROM media_probe_state WHERE media_item_id = ?1",
        media_item_id
    )
    .fetch_optional(pool)
    .await
    .map_err(ModelError::from)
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
            .map_err(ModelError::from)?;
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
        .map_err(ModelError::from)?;
    rx.await
        .map_err(|_| ModelError::WriteUnavailable("write actor stopped".to_string()))?
        .map_err(ModelError::from)?;

    find_by_media_item_id(pool, media_item_id)
        .await?
        .ok_or_else(|| ModelError::MediaItemNotFound("probe state row missing".to_string()))
}
