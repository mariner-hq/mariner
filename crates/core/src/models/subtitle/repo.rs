use super::model::{NewSubtitle, Subtitle};
use crate::domain::{ItemId, SubtitleId};
use crate::models::error::ModelError;
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WriteCommand};
use tokio::sync::oneshot;

// ---------------------------------------------------------------------------
// Subtitle repository functions
// ---------------------------------------------------------------------------

/// Insert a subtitle track row, ignoring rows that would violate the
/// `UNIQUE(media_item_id, source, track_index)` constraint.
///
/// `INSERT OR IGNORE` makes re-discovery idempotent for embedded tracks
/// (the same ffprobe stream re-probed twice inserts once). External rows
/// carry `track_index = NULL`, which SQLite treats as distinct in UNIQUE
/// indexes, so the constraint never dedupes sidecars — the discovery
/// check-then-insert flow guards those.
///
/// The WriteActor's `GenericInsert` is a plain `INSERT`, so a UNIQUE
/// constraint violation surfaces as an error; we treat that specific error
/// as success to preserve the idempotent semantics.
pub async fn insert_or_ignore(
    write_actor: &WriteActorHandle,
    new: &NewSubtitle,
) -> Result<(), ModelError> {
    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::GenericInsert {
            table: TableName::Subtitles,
            columns: vec![
                "id",
                "media_item_id",
                "language",
                "format",
                "source",
                "forced",
                "is_default",
                "track_index",
                "file_path",
                "converted_path",
                "created_at",
                "updated_at",
            ],
            values: vec![
                SqlValue::text(SubtitleId::new().to_string()),
                SqlValue::text(new.media_item_id.to_string()),
                SqlValue::opt_text(new.language.as_deref()),
                SqlValue::text(&new.format),
                SqlValue::text(new.source.as_str()),
                SqlValue::integer(if new.forced { 1 } else { 0 }),
                SqlValue::integer(if new.is_default { 1 } else { 0 }),
                SqlValue::opt_integer(new.track_index),
                SqlValue::opt_text(new.file_path.as_deref()),
                SqlValue::opt_text(new.converted_path.as_deref()),
                SqlValue::integer(new.created_at),
                SqlValue::integer(new.updated_at),
            ],
            reply: tx,
        })
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    match rx.await {
        Ok(Ok(_)) => Ok(()),
        Ok(Err(e)) if e.to_string().contains("UNIQUE constraint failed") => Ok(()),
        Ok(Err(e)) => Err(ModelError::DatabaseError(e.to_string())),
        Err(_) => Err(ModelError::DatabaseError("write actor stopped".to_string())),
    }
}

/// Find all subtitle tracks for a media item — embedded first (by track
/// index), then sidecars (by path).
pub async fn find_by_media_item_id(
    pool: &sqlx::SqlitePool,
    media_item_id: ItemId,
) -> Result<Vec<Subtitle>, ModelError> {
    sqlx::query_as::<_, Subtitle>(
        "SELECT id, media_item_id, language, format, source, forced, is_default, \
                    track_index, file_path, converted_path, created_at, updated_at \
             FROM subtitles WHERE media_item_id = ?1 \
             ORDER BY source, track_index, file_path",
    )
    .bind(media_item_id)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find a single subtitle track, scoped to its owning media item.
///
/// Used by the serve endpoint — a track id that exists but belongs to a
/// different item must not be servable via another item's URL.
pub async fn find_by_id_and_item(
    pool: &sqlx::SqlitePool,
    track_id: SubtitleId,
    media_item_id: ItemId,
) -> Result<Option<Subtitle>, ModelError> {
    sqlx::query_as::<_, Subtitle>(
        "SELECT id, media_item_id, language, format, source, forced, is_default, \
                    track_index, file_path, converted_path, created_at, updated_at \
             FROM subtitles WHERE id = ?1 AND media_item_id = ?2",
    )
    .bind(track_id)
    .bind(media_item_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Record the extracted standalone file for an embedded track (MAR-030:
/// extraction happens on the first serve request, then the path is cached
/// in this row so later requests skip extraction).
pub async fn mark_extracted(
    write_actor: &WriteActorHandle,
    track_id: SubtitleId,
    file_path: &str,
) -> Result<(), ModelError> {
    let now = crate::util::now_secs()?;

    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::GenericUpdate {
            table: TableName::Subtitles,
            set_columns: vec!["file_path", "updated_at"],
            set_values: vec![SqlValue::text(file_path), SqlValue::integer(now)],
            filter_columns: vec!["id"],
            filter_values: vec![SqlValue::text(track_id.to_string())],
            reply: tx,
        })
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    rx.await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(())
}

/// Record the converted WebVTT cache file for a track (MAR-030: conversion
/// happens on the first serve request, then the path is cached in this row
/// so later requests skip conversion).
pub async fn mark_converted(
    write_actor: &WriteActorHandle,
    track_id: SubtitleId,
    converted_path: &str,
) -> Result<(), ModelError> {
    let now = crate::util::now_secs()?;

    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::GenericUpdate {
            table: TableName::Subtitles,
            set_columns: vec!["converted_path", "updated_at"],
            set_values: vec![SqlValue::text(converted_path), SqlValue::integer(now)],
            filter_columns: vec!["id"],
            filter_values: vec![SqlValue::text(track_id.to_string())],
            reply: tx,
        })
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    rx.await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(())
}
