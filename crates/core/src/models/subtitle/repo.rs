use super::model::{NewSubtitle, Subtitle};
use crate::domain::{ItemId, SubtitleId};
use crate::models::error::ModelError;
use sqlx::{Executor, Sqlite};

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
/// Accepts any sqlx executor so the discovery flow can insert all rows for
/// an item in a single transaction.
pub async fn insert_or_ignore(
    executor: impl Executor<'_, Database = Sqlite>,
    new: &NewSubtitle,
) -> Result<(), ModelError> {
    sqlx::query(
        "INSERT OR IGNORE INTO subtitles \
             (id, media_item_id, language, format, source, forced, is_default, \
              track_index, file_path, converted_path, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
    )
    .bind(SubtitleId::new())
    .bind(&new.media_item_id)
    .bind(&new.language)
    .bind(&new.format)
    .bind(new.source.as_str())
    .bind(new.forced)
    .bind(new.is_default)
    .bind(new.track_index)
    .bind(&new.file_path)
    .bind(&new.converted_path)
    .bind(new.created_at)
    .bind(new.updated_at)
    .execute(executor)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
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
    pool: &sqlx::SqlitePool,
    track_id: SubtitleId,
    file_path: &str,
) -> Result<(), ModelError> {
    sqlx::query("UPDATE subtitles SET file_path = ?1, updated_at = ?2 WHERE id = ?3")
        .bind(file_path)
        .bind(crate::util::now_secs()?)
        .bind(track_id)
        .execute(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}

/// Record the converted WebVTT cache file for a track (MAR-030: conversion
/// happens on the first serve request, then the path is cached in this row
/// so later requests skip conversion).
pub async fn mark_converted(
    pool: &sqlx::SqlitePool,
    track_id: SubtitleId,
    converted_path: &str,
) -> Result<(), ModelError> {
    sqlx::query("UPDATE subtitles SET converted_path = ?1, updated_at = ?2 WHERE id = ?3")
        .bind(converted_path)
        .bind(crate::util::now_secs()?)
        .bind(track_id)
        .execute(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}
