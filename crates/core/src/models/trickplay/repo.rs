use super::model::{TrickplayData, TrickplaySpriteResult};
use crate::domain::{ItemId, TrickplayId};
use crate::models::error::ModelError;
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
    media_item_id: ItemId,
    result: &TrickplaySpriteResult,
    source_mtime: i64,
) -> Result<TrickplayData, ModelError> {
    let now = crate::util::now_secs()?;

    let id = TrickplayId::new();
    let row = sqlx::query_as::<_, TrickplayData>(
        "INSERT INTO trickplay_data \
             (id, media_item_id, frame_count, interval_seconds, thumb_width, thumb_height, \
              tile_columns, tile_rows, sprite_path, manifest_json, source_mtime, \
              created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13) \
             ON CONFLICT(media_item_id) DO UPDATE SET \
             frame_count = excluded.frame_count, \
             interval_seconds = excluded.interval_seconds, \
             thumb_width = excluded.thumb_width, \
             thumb_height = excluded.thumb_height, \
             tile_columns = excluded.tile_columns, \
             tile_rows = excluded.tile_rows, \
             sprite_path = excluded.sprite_path, \
             manifest_json = excluded.manifest_json, \
             source_mtime = excluded.source_mtime, \
             updated_at = excluded.updated_at \
             RETURNING id, media_item_id, frame_count, interval_seconds, \
                       thumb_width, thumb_height, tile_columns, tile_rows, \
                       sprite_path, manifest_json, source_mtime, \
                       created_at, updated_at",
    )
    .bind(id)
    .bind(media_item_id)
    .bind(result.frame_count)
    .bind(result.interval_seconds)
    .bind(result.thumb_width)
    .bind(result.thumb_height)
    .bind(result.tile_columns)
    .bind(result.tile_rows)
    .bind(&result.sprite_path)
    .bind(&result.manifest_json)
    .bind(source_mtime)
    .bind(now)
    .bind(now)
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(row)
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
