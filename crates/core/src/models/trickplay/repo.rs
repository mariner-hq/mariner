use super::model::{TrickplayData, TrickplaySpriteResult};
use crate::domain::{ItemId, TrickplayId};
use crate::models::error::ModelError;
use crate::write_actor::{SqlValue, TableName, WriteActorHandle};
use sqlx::SqlitePool;

// ---------------------------------------------------------------------------
// TrickplayData repository functions
// ---------------------------------------------------------------------------

/// Store trickplay sprite data for a media item.
///
/// Upserts on `media_item_id` — re-generation updates the existing row,
/// preserving `created_at`. Same pattern as `store_probe_result` in the
/// technical_info repository.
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

/// Find the trickplay row for a media item, if one has been generated.
///
/// Absence is a normal state (not yet generated) — not an error, matching
/// the cache-lookup convention of `media_metadata` and `media_technical_info`.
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

/// Find the trickplay row for a media item.
///
/// Returns `ModelError::TrickplayNotFound` when no row exists — used by
/// the serve endpoint whose callers expect a clean 404.
pub async fn find_by_media_item_id(
    pool: &SqlitePool,
    media_item_id: ItemId,
) -> Result<TrickplayData, ModelError> {
    let missing_id = media_item_id.to_string();
    find_optional_by_media_item_id(pool, media_item_id)
        .await?
        .ok_or(ModelError::TrickplayNotFound(missing_id))
}
