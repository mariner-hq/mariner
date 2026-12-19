use super::model::{DetectionMethod, MarkerKind, MarkerSource, MediaMarker, NewMarker};
use crate::models::error::ModelError;
use crate::write_actor::WriteActorHandle;
use crate::{ItemId, MediaMarkerId};
use sqlx::SqlitePool;

/// Find all markers for an item in the player's precedence order: manual >
/// detection > embedded, then by start time.
pub async fn find_by_item(
    pool: &SqlitePool,
    media_item_id: ItemId,
) -> Result<Vec<MediaMarker>, ModelError> {
    sqlx::query_as!(
        MediaMarker,
        "SELECT id AS \"id!: MediaMarkerId\", \
                media_item_id AS \"media_item_id!: ItemId\", \
                kind AS \"kind!: MarkerKind\", \
                start_seconds AS \"start_seconds!: f64\", \
                end_seconds AS \"end_seconds?: f64\", \
                title AS \"title?: String\", \
                source AS \"source!: MarkerSource\", \
                confidence AS \"confidence?: f64\", \
                derived_from_chapter_id AS \"derived_from_chapter_id?: MediaMarkerId\", \
                detection_method AS \"detection_method?: DetectionMethod\", \
                created_at AS \"created_at!: i64\", \
                updated_at AS \"updated_at!: i64\" \
         FROM media_markers \
         WHERE media_item_id = ?1 \
         ORDER BY CASE kind WHEN 'intro' THEN 0 WHEN 'credits' THEN 1 ELSE 2 END, \
                  CASE source WHEN 'manual' THEN 0 WHEN 'detection' THEN 1 ELSE 2 END, \
                  start_seconds",
        media_item_id
    )
    .fetch_all(pool)
    .await
    .map_err(ModelError::from)
}

/// Replace all markers of one (item, kind, source) with `markers`. An empty slice
/// clears that layer's rows of the kind (e.g. a re-analysis that found nothing
/// replaces stale detection rows).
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
        .map_err(ModelError::from)?;
    rx.await
        .map_err(|_| ModelError::WriteUnavailable("write actor stopped".to_string()))?
        .map_err(ModelError::from)?;
    Ok(())
}

/// Delete every `manual` row of the kind, restoring the automatic
/// embedded/detection markers without touching them.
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
        .map_err(ModelError::from)?;
    rx.await
        .map_err(|_| ModelError::WriteUnavailable("write actor stopped".to_string()))?
        .map_err(ModelError::from)?;
    Ok(())
}
