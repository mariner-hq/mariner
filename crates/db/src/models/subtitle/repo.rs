use super::model::{NewSubtitle, Subtitle};
use crate::models::error::ModelError;
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WriteCommand};
use crate::{ItemId, SubtitleId};
use tokio::sync::oneshot;

/// Insert a track, absorbing the `UNIQUE(media_item_id, source, track_index)`
/// violation so re-discovery is idempotent.
///
/// Sidecars carry `track_index = NULL`, which SQLite treats as distinct, so the
/// constraint never dedupes them — discovery check-then-inserts those instead.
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

/// Delete a track scoped to its owning item; the bool reports whether a row was
/// removed.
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

/// All tracks for an item: embedded first (by track index), then sidecars (by
/// path).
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

/// Embedded tracks only, by track index — backs the technical-info view.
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

/// Batch variant of [`find_by_media_item_id`], keyed by item, so the background
/// pre-extraction pass issues one query instead of one per item.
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

/// How many provider-downloaded tracks an item has — the per-item cache/abuse
/// guard on fetches.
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

/// The track, scoped to its owning item: a track id belonging to another item
/// must not be servable through this item's URL.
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

/// Cache the extracted file path so later serve requests skip extraction.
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

/// Cache the converted WebVTT path so later serve requests skip conversion.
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

/// Items with embedded text tracks not yet converted to WebVTT — the background
/// pre-extraction work list.
///
/// Bounded by `limit`; the caller repeats until fewer than `limit` rows come
/// back.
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
