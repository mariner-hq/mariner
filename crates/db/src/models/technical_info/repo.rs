use super::model::{MediaAudioTrack, MediaTechnicalInfo};
use crate::ItemId;
use crate::models::error::ModelError;
use mariner_types::ProbedTechnicalInfo;
use sqlx::SqlitePool;
use std::collections::HashMap;

/// Store a probed file's technical data: upsert the summary row on
/// `media_item_id` (preserving `created_at`) and replace the audio/subtitle track
/// rows, all in one transaction so a partial failure rolls back everything.
// Used by the api crate's tests via the test-utils feature.
#[cfg_attr(not(feature = "test-utils"), allow(dead_code))]
pub async fn store_probe_result(
    pool: &SqlitePool,
    write_actor: &crate::write_actor::WriteActorHandle,
    media_item_id: ItemId,
    probed: &ProbedTechnicalInfo,
) -> Result<MediaTechnicalInfo, ModelError> {
    let item = crate::models::media_item::find_by_id(pool, media_item_id.clone()).await?;

    let (tx, rx) = tokio::sync::oneshot::channel();
    write_actor
        .send_low(crate::write_actor::WriteCommand::ProbeItem {
            item_id: media_item_id.clone(),
            library_id: item.library_id,
            probed: Box::new(probed.clone()),
            source_mtime: item.mtime,
            source_size: item.size,
            probe_version: mariner_types::PROBE_VERSION,
            reply: tx,
        })
        .await
        .map_err(ModelError::from)?;
    rx.await
        .map_err(|_| ModelError::WriteUnavailable("write actor stopped".to_string()))?
        .map_err(ModelError::from)?;

    find_optional_by_media_item_id(pool, media_item_id.clone())
        .await?
        .ok_or_else(|| ModelError::MediaItemNotFound(media_item_id.to_string()))
}

/// The summary technical row for a media item, if probed. Absence is normal (the
/// item has not been probed yet), matching the metadata cache-lookup convention.
pub async fn find_optional_by_media_item_id(
    pool: &SqlitePool,
    media_item_id: ItemId,
) -> Result<Option<MediaTechnicalInfo>, ModelError> {
    sqlx::query_as::<_, MediaTechnicalInfo>(
        "SELECT id, media_item_id, container, video_codec, video_profile, \
                    video_pix_fmt, color_transfer, color_primaries, \
                    color_space, color_range, mastering_display, \
                    max_content_light_level, max_frame_average_light_level, \
                    dolby_vision_profile, dolby_vision_level, \
                    audio_codec, audio_channels, audio_sample_rate, \
                    resolution_width, resolution_height, video_frame_rate, duration_seconds, \
                    created_at, updated_at \
             FROM media_technical_info WHERE media_item_id = ?1",
    )
    .bind(media_item_id)
    .fetch_optional(pool)
    .await
    .map_err(ModelError::from)
}

/// The summary rows for many items in one query, keyed by item — the marker
/// pipeline reads a whole season without one query per episode; unprobed items
/// are simply absent. Empty input skips the query.
pub async fn find_for_items_batch(
    pool: &SqlitePool,
    media_item_ids: &[ItemId],
) -> Result<HashMap<ItemId, MediaTechnicalInfo>, ModelError> {
    if media_item_ids.is_empty() {
        return Ok(HashMap::new());
    }

    // SQLite's default host-parameter limit is 999; chunk below it so a season
    // batch cannot fail with "too many SQL variables".
    const CHUNK: usize = 500;
    let mut by_item = HashMap::with_capacity(media_item_ids.len());
    for chunk in media_item_ids.chunks(CHUNK) {
        let mut builder = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
            "SELECT id, media_item_id, container, video_codec, video_profile, \
                    video_pix_fmt, color_transfer, color_primaries, \
                    color_space, color_range, mastering_display, \
                    max_content_light_level, max_frame_average_light_level, \
                    dolby_vision_profile, dolby_vision_level, \
                    audio_codec, audio_channels, audio_sample_rate, \
                    resolution_width, resolution_height, video_frame_rate, duration_seconds, \
                    created_at, updated_at \
             FROM media_technical_info WHERE media_item_id IN (",
        );
        let mut separated = builder.separated(", ");
        for id in chunk {
            separated.push_bind(id.clone());
        }
        separated.push_unseparated(")");
        let rows = builder
            .build_query_as::<MediaTechnicalInfo>()
            .fetch_all(pool)
            .await
            .map_err(ModelError::from)?;
        for row in rows {
            by_item.insert(row.media_item_id.clone(), row);
        }
    }
    Ok(by_item)
}

/// Find all probed audio tracks for a media item, ordered by track index.
pub async fn find_audio_tracks_by_media_item_id(
    pool: &SqlitePool,
    media_item_id: ItemId,
) -> Result<Vec<MediaAudioTrack>, ModelError> {
    sqlx::query_as::<_, MediaAudioTrack>(
        "SELECT id, media_item_id, track_index, codec, language, channels, created_at \
             FROM media_audio_tracks WHERE media_item_id = ?1 \
             ORDER BY track_index",
    )
    .bind(media_item_id)
    .fetch_all(pool)
    .await
    .map_err(ModelError::from)
}
