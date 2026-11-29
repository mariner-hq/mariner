use super::model::{MarkerKind, MarkerSource, MediaMarker, NewMarker};
use crate::ItemId;
use crate::models::error::ModelError;
use crate::write_actor::WriteActorHandle;
use sqlx::SqlitePool;

/// Find all markers for a media item in the player's precedence order:
/// manual > detection > embedded, then by start time (D-2/D-3).
pub async fn find_by_item(
    pool: &SqlitePool,
    media_item_id: ItemId,
) -> Result<Vec<MediaMarker>, ModelError> {
    sqlx::query_as::<_, MediaMarker>(
        "SELECT id, media_item_id, kind, start_seconds, end_seconds, title, source, \
                confidence, derived_from_chapter_id, detection_method, created_at, updated_at \
             FROM media_markers \
             WHERE media_item_id = ?1 \
             ORDER BY CASE kind WHEN 'intro' THEN 0 WHEN 'credits' THEN 1 ELSE 2 END, \
                      CASE source WHEN 'manual' THEN 0 WHEN 'detection' THEN 1 ELSE 2 END, \
                      start_seconds",
    )
    .bind(media_item_id)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Replace all markers of one (item, kind, source) with `markers` — the
/// source-scoped write of D-2. An empty slice clears that layer's rows of the
/// kind (e.g. a re-analysis that found nothing replaces stale detection rows).
pub async fn replace_kind(
    write_actor: &WriteActorHandle,
    media_item_id: ItemId,
    kind: MarkerKind,
    source: MarkerSource,
    markers: &[NewMarker],
) -> Result<(), ModelError> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    write_actor
        .send_low(crate::write_actor::WriteCommand::ReplaceMarkers {
            item_id: media_item_id.clone(),
            kind,
            source,
            markers: markers.to_vec(),
            reply: tx,
        })
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    rx.await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}

/// Delete every `manual` row of the kind — restore the automatic
/// (embedded/detection) markers without touching them (D-2).
pub async fn clear_manual(
    write_actor: &WriteActorHandle,
    media_item_id: ItemId,
    kind: MarkerKind,
) -> Result<(), ModelError> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    write_actor
        .send_low(crate::write_actor::WriteCommand::ClearManualMarkers {
            item_id: media_item_id.clone(),
            kind,
            reply: tx,
        })
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    rx.await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}
