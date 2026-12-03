use super::model::{TrickplayData, TrickplaySpriteResult};
use crate::models::error::ModelError;
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WritePriority};
use crate::{ItemId, TrickplayId};
use sqlx::SqlitePool;

/// Upserts on `media_item_id`, so re-generation updates the row and keeps
/// `created_at`.
pub async fn store_trickplay_data(
    pool: &SqlitePool,
    write_actor: &WriteActorHandle,
    media_item_id: ItemId,
    result: &TrickplaySpriteResult,
    source_mtime: i64,
) -> Result<TrickplayData, ModelError> {
    let now = crate::util::now_secs()?;
    let id = TrickplayId::new();

    write_actor
        .upsert(
            WritePriority::Low,
            TableName::TrickplayData,
            vec![
                "id",
                "media_item_id",
                "frame_count",
                "interval_seconds",
                "thumb_width",
                "thumb_height",
                "tile_columns",
                "tile_rows",
                "sprite_path",
                "manifest_json",
                "source_mtime",
                "created_at",
                "updated_at",
            ],
            vec![
                SqlValue::text(id.to_string()),
                SqlValue::text(media_item_id.to_string()),
                SqlValue::integer(result.frame_count),
                SqlValue::integer(result.interval_seconds),
                SqlValue::integer(result.thumb_width),
                SqlValue::integer(result.thumb_height),
                SqlValue::integer(result.tile_columns),
                SqlValue::integer(result.tile_rows),
                SqlValue::text(&result.sprite_path),
                SqlValue::text(&result.manifest_json),
                SqlValue::integer(source_mtime),
                SqlValue::integer(now),
                SqlValue::integer(now),
            ],
            vec!["media_item_id"],
            vec![
                "frame_count",
                "interval_seconds",
                "thumb_width",
                "thumb_height",
                "tile_columns",
                "tile_rows",
                "sprite_path",
                "manifest_json",
                "source_mtime",
                "updated_at",
            ],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    find_optional_by_media_item_id(pool, media_item_id.clone())
        .await?
        .ok_or_else(|| ModelError::TrickplayNotFound(media_item_id.to_string()))
}

/// Absence means "not yet generated" — a normal state, not an error.
pub async fn find_optional_by_media_item_id(
    pool: &SqlitePool,
    media_item_id: ItemId,
) -> Result<Option<TrickplayData>, ModelError> {
    sqlx::query_as::<_, TrickplayData>(
        "SELECT id, media_item_id, frame_count, interval_seconds, \
                    thumb_width, thumb_height, tile_columns, tile_rows, \
                    sprite_path, manifest_json, source_mtime, \
                    created_at, updated_at \
             FROM trickplay_data WHERE media_item_id = ?1",
    )
    .bind(media_item_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Returns `TrickplayNotFound` when no row exists, so serve callers get a clean
/// 404.
pub async fn find_by_media_item_id(
    pool: &SqlitePool,
    media_item_id: ItemId,
) -> Result<TrickplayData, ModelError> {
    let missing_id = media_item_id.to_string();
    find_optional_by_media_item_id(pool, media_item_id)
        .await?
        .ok_or(ModelError::TrickplayNotFound(missing_id))
}
