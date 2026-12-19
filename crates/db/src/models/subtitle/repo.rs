use super::model::{NewSubtitle, Subtitle, SubtitleSource};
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
        .map_err(ModelError::from)?;

    match rx.await {
        Ok(Ok(_)) => Ok(()),
        Ok(Err(e)) if e.is_unique_violation() => Ok(()),
        Ok(Err(e)) => Err(ModelError::from(e)),
        Err(_) => Err(ModelError::WriteUnavailable(
            "write actor stopped".to_string(),
        )),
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
        .map_err(ModelError::from)?;
    let rows = rx
        .await
        .map_err(|_| ModelError::WriteUnavailable("write actor stopped".to_string()))?
        .map_err(ModelError::from)?;
    Ok(rows > 0)
}

/// All tracks for an item: embedded first (by track index), then sidecars (by
/// path).
pub async fn find_by_media_item_id(
    pool: &sqlx::SqlitePool,
    media_item_id: ItemId,
) -> Result<Vec<Subtitle>, ModelError> {
    sqlx::query_as!(
        Subtitle,
        "SELECT id AS \"id!: SubtitleId\", \
                media_item_id AS \"media_item_id!: ItemId\", \
                language AS \"language?: String\", \
                title AS \"title?: String\", \
                format AS \"format!: String\", \
                source AS \"source!: SubtitleSource\", \
                forced AS \"forced!: bool\", \
                is_default AS \"is_default!: bool\", \
                hearing_impaired AS \"hearing_impaired!: bool\", \
                track_index AS \"track_index?: i64\", \
                file_path AS \"file_path?: String\", \
                converted_path AS \"converted_path?: String\", \
                provider AS \"provider?: String\", \
                provider_file_id AS \"provider_file_id?: String\", \
                created_at AS \"created_at!: i64\", \
                updated_at AS \"updated_at!: i64\" \
         FROM subtitles WHERE media_item_id = ?1 \
         ORDER BY CASE source WHEN 'embedded' THEN 0 WHEN 'external' THEN 1 ELSE 2 END, \
                  track_index, file_path",
        media_item_id
    )
    .fetch_all(pool)
    .await
    .map_err(ModelError::from)
}

/// Embedded tracks only, by track index — backs the technical-info view.
pub async fn find_embedded_by_media_item_id(
    pool: &sqlx::SqlitePool,
    media_item_id: ItemId,
) -> Result<Vec<Subtitle>, ModelError> {
    sqlx::query_as!(
        Subtitle,
        "SELECT id AS \"id!: SubtitleId\", \
                media_item_id AS \"media_item_id!: ItemId\", \
                language AS \"language?: String\", \
                title AS \"title?: String\", \
                format AS \"format!: String\", \
                source AS \"source!: SubtitleSource\", \
                forced AS \"forced!: bool\", \
                is_default AS \"is_default!: bool\", \
                hearing_impaired AS \"hearing_impaired!: bool\", \
                track_index AS \"track_index?: i64\", \
                file_path AS \"file_path?: String\", \
                converted_path AS \"converted_path?: String\", \
                provider AS \"provider?: String\", \
                provider_file_id AS \"provider_file_id?: String\", \
                created_at AS \"created_at!: i64\", \
                updated_at AS \"updated_at!: i64\" \
         FROM subtitles WHERE media_item_id = ?1 AND source = 'embedded' \
         ORDER BY track_index",
        media_item_id
    )
    .fetch_all(pool)
    .await
    .map_err(ModelError::from)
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
        .map_err(ModelError::from)?;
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
    let row = sqlx::query_scalar!(
        "SELECT COUNT(*) AS \"count!: i64\" FROM subtitles \
         WHERE media_item_id = ?1 AND source = 'downloaded'",
        media_item_id
    )
    .fetch_one(pool)
    .await
    .map_err(ModelError::from)?;
    Ok(row)
}

/// The track, scoped to its owning item: a track id belonging to another item
/// must not be servable through this item's URL.
pub async fn find_by_id_and_item(
    pool: &sqlx::SqlitePool,
    track_id: SubtitleId,
    media_item_id: ItemId,
) -> Result<Option<Subtitle>, ModelError> {
    sqlx::query_as!(
        Subtitle,
        "SELECT id AS \"id!: SubtitleId\", \
                media_item_id AS \"media_item_id!: ItemId\", \
                language AS \"language?: String\", \
                title AS \"title?: String\", \
                format AS \"format!: String\", \
                source AS \"source!: SubtitleSource\", \
                forced AS \"forced!: bool\", \
                is_default AS \"is_default!: bool\", \
                hearing_impaired AS \"hearing_impaired!: bool\", \
                track_index AS \"track_index?: i64\", \
                file_path AS \"file_path?: String\", \
                converted_path AS \"converted_path?: String\", \
                provider AS \"provider?: String\", \
                provider_file_id AS \"provider_file_id?: String\", \
                created_at AS \"created_at!: i64\", \
                updated_at AS \"updated_at!: i64\" \
         FROM subtitles WHERE id = ?1 AND media_item_id = ?2",
        track_id,
        media_item_id
    )
    .fetch_optional(pool)
    .await
    .map_err(ModelError::from)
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
        .map_err(ModelError::from)?;
    rx.await
        .map_err(|_| ModelError::WriteUnavailable("write actor stopped".to_string()))?
        .map_err(ModelError::from)?;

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
        .map_err(ModelError::from)?;
    rx.await
        .map_err(|_| ModelError::WriteUnavailable("write actor stopped".to_string()))?
        .map_err(ModelError::from)?;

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
    let rows = sqlx::query_as!(
        UnconvertedEmbeddedItem,
        "SELECT DISTINCT s.media_item_id AS \"media_item_id!: ItemId\", \
                m.path AS \"path!: String\" \
             FROM subtitles s JOIN media_items m ON m.id = s.media_item_id \
             WHERE s.source = 'embedded' AND s.converted_path IS NULL \
               AND s.track_index IS NOT NULL \
               AND s.format IN ('srt', 'ass', 'vtt') \
               AND m.missing_since IS NULL \
             LIMIT ?1",
        limit
    )
    .fetch_all(pool)
    .await
    .map_err(ModelError::from)?;
    Ok(rows
        .into_iter()
        .map(|row| (row.media_item_id, row.path))
        .collect())
}

struct UnconvertedEmbeddedItem {
    media_item_id: ItemId,
    path: String,
}
