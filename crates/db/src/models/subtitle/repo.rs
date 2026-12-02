use super::model::{NewSubtitle, Subtitle};
use crate::models::error::ModelError;
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WriteCommand};
use crate::{ItemId, SubtitleId};
use tokio::sync::oneshot;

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
                "title",
                "format",
                "source",
                "forced",
                "is_default",
                "hearing_impaired",
                "track_index",
                "file_path",
                "converted_path",
                "provider",
                "provider_file_id",
                "created_at",
                "updated_at",
            ],
            values: vec![
                SqlValue::text(SubtitleId::new().to_string()),
                SqlValue::text(new.media_item_id.to_string()),
                SqlValue::opt_text(new.language.as_deref()),
                SqlValue::opt_text(new.title.as_deref()),
                SqlValue::text(&new.format),
                SqlValue::text(new.source.as_str()),
                SqlValue::integer(if new.forced { 1 } else { 0 }),
                SqlValue::integer(if new.is_default { 1 } else { 0 }),
                SqlValue::integer(if new.hearing_impaired { 1 } else { 0 }),
                SqlValue::opt_integer(new.track_index),
                SqlValue::opt_text(new.file_path.as_deref()),
                SqlValue::opt_text(new.converted_path.as_deref()),
                SqlValue::opt_text(new.provider.as_deref()),
                SqlValue::opt_text(new.provider_file_id.as_deref()),
                SqlValue::integer(new.created_at),
                SqlValue::integer(new.updated_at),
            ],
            reply: tx,
        })
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    match rx.await {
        Ok(Ok(_)) => Ok(()),
        Ok(Err(e)) if e.is_unique_violation() => Ok(()),
        Ok(Err(e)) => Err(ModelError::DatabaseError(e.to_string())),
        Err(_) => Err(ModelError::DatabaseError("write actor stopped".to_string())),
    }
}

/// Delete a subtitle track row, scoped to its owning media item. Returns true
/// when a row was removed.
pub async fn delete(
    write_actor: &WriteActorHandle,
    id: SubtitleId,
    media_item_id: ItemId,
) -> Result<bool, ModelError> {
    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::GenericDelete {
            table: TableName::Subtitles,
            filter_columns: vec!["id", "media_item_id"],
            filter_values: vec![
                SqlValue::text(id.to_string()),
                SqlValue::text(media_item_id.to_string()),
            ],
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

/// Find all subtitle tracks for a media item — embedded first (by track
/// index), then sidecars (by path).
pub async fn find_by_media_item_id(
    pool: &sqlx::SqlitePool,
    media_item_id: ItemId,
) -> Result<Vec<Subtitle>, ModelError> {
    sqlx::query_as::<_, Subtitle>(
        "SELECT id, media_item_id, language, title, format, source, forced, is_default, \
                    hearing_impaired, track_index, file_path, converted_path, provider, \
                    provider_file_id, created_at, updated_at \
             FROM subtitles WHERE media_item_id = ?1 \
             ORDER BY CASE source WHEN 'embedded' THEN 0 WHEN 'external' THEN 1 ELSE 2 END, \
                      track_index, file_path",
    )
    .bind(media_item_id)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find the embedded subtitle rows for an item (probe-discovered), ordered by
/// track index. Backs the technical-info view.
pub async fn find_embedded_by_media_item_id(
    pool: &sqlx::SqlitePool,
    media_item_id: ItemId,
) -> Result<Vec<Subtitle>, ModelError> {
    sqlx::query_as::<_, Subtitle>(
        "SELECT id, media_item_id, language, title, format, source, forced, is_default, \
                    hearing_impaired, track_index, file_path, converted_path, provider, \
                    provider_file_id, created_at, updated_at \
             FROM subtitles WHERE media_item_id = ?1 AND source = 'embedded' \
             ORDER BY track_index",
    )
    .bind(media_item_id)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find all subtitle tracks for a set of media items in one query, keyed by
/// item. Batched counterpart of [`find_by_media_item_id`] — used by the
/// background pre-extraction pass so it does not issue one query per item.
pub async fn find_by_media_item_ids(
    pool: &sqlx::SqlitePool,
    media_item_ids: &[ItemId],
) -> Result<std::collections::HashMap<ItemId, Vec<Subtitle>>, ModelError> {
    if media_item_ids.is_empty() {
        return Ok(std::collections::HashMap::new());
    }
    let mut builder = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
        "SELECT id, media_item_id, language, title, format, source, forced, is_default, \
                hearing_impaired, track_index, file_path, converted_path, provider, \
                provider_file_id, created_at, updated_at \
         FROM subtitles WHERE media_item_id IN (",
    );
    let mut separated = builder.separated(", ");
    for id in media_item_ids {
        separated.push_bind(id.clone());
    }
    separated.push_unseparated(")");
    let rows: Vec<Subtitle> = builder
        .build_query_as::<Subtitle>()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    let mut by_item: std::collections::HashMap<ItemId, Vec<Subtitle>> =
        std::collections::HashMap::new();
    for row in rows {
        by_item
            .entry(row.media_item_id.clone())
            .or_default()
            .push(row);
    }
    Ok(by_item)
}

/// Count the provider-`downloaded` subtitle rows for an item. Bounds how many
/// provider fetches a single item can accumulate (cache/abuse guard).
pub async fn count_downloaded_by_item(
    pool: &sqlx::SqlitePool,
    media_item_id: ItemId,
) -> Result<i64, ModelError> {
    let row = sqlx::query_scalar::<_, i64>(
        "SELECT COUNT(*) FROM subtitles WHERE media_item_id = ?1 AND source = 'downloaded'",
    )
    .bind(media_item_id)
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row)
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
        "SELECT id, media_item_id, language, title, format, source, forced, is_default, \
                    hearing_impaired, track_index, file_path, converted_path, provider, \
                    provider_file_id, created_at, updated_at \
             FROM subtitles WHERE id = ?1 AND media_item_id = ?2",
    )
    .bind(track_id)
    .bind(media_item_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Record the extracted standalone file for an embedded track. Extraction
/// happens on the first serve request, then the path is cached in this row so
/// later requests skip extraction.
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
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    rx.await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(())
}

/// Record the converted WebVTT cache file for a track. Conversion happens on
/// the first serve request, then the path is cached in this row so later
/// requests skip conversion.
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
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    rx.await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(())
}

/// Find items with embedded text subtitle tracks that have not been
/// materialized to WebVTT yet — the background pre-extraction work list.
///
/// Bounded by `limit`; the caller runs it repeatedly until it returns fewer
/// than `limit` rows.
pub async fn find_items_with_unconverted_embedded(
    pool: &sqlx::SqlitePool,
    limit: i64,
) -> Result<Vec<(ItemId, String)>, ModelError> {
    sqlx::query_as::<_, (ItemId, String)>(
        "SELECT DISTINCT s.media_item_id, m.path \
             FROM subtitles s JOIN media_items m ON m.id = s.media_item_id \
             WHERE s.source = 'embedded' AND s.converted_path IS NULL \
               AND s.track_index IS NOT NULL \
               AND s.format IN ('srt', 'ass', 'vtt') \
               AND m.missing_since IS NULL \
             LIMIT ?1",
    )
    .bind(limit)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}
