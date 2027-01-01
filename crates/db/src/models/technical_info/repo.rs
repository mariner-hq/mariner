use super::model::{MediaAudioTrack, MediaTechnicalInfo};
use crate::models::error::ModelError;
use crate::{ItemId, MediaAudioTrackId, MediaTechnicalInfoId};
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
    sqlx::query_as!(
        MediaTechnicalInfo,
        "SELECT id AS \"id!: MediaTechnicalInfoId\", \
                media_item_id AS \"media_item_id!: ItemId\", \
                container AS \"container?: String\", \
                video_codec AS \"video_codec?: String\", \
                video_profile AS \"video_profile?: String\", \
                video_pix_fmt AS \"video_pix_fmt?: String\", \
                color_transfer AS \"color_transfer?: String\", \
                color_primaries AS \"color_primaries?: String\", \
                color_space AS \"color_space?: String\", \
                color_range AS \"color_range?: String\", \
                mastering_display AS \"mastering_display?: String\", \
                max_content_light_level AS \"max_content_light_level?: i64\", \
                max_frame_average_light_level AS \"max_frame_average_light_level?: i64\", \
                dolby_vision_profile AS \"dolby_vision_profile?: i64\", \
                dolby_vision_level AS \"dolby_vision_level?: i64\", \
                audio_codec AS \"audio_codec?: String\", \
                audio_channels AS \"audio_channels?: i64\", \
                audio_sample_rate AS \"audio_sample_rate?: i64\", \
                resolution_width AS \"resolution_width?: i64\", \
                resolution_height AS \"resolution_height?: i64\", \
                video_frame_rate AS \"video_frame_rate?: f64\", \
                duration_seconds AS \"duration_seconds?: f64\", \
                created_at AS \"created_at!: i64\", \
                updated_at AS \"updated_at!: i64\" \
         FROM media_technical_info WHERE media_item_id = ?1",
        media_item_id
    )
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

/// Only a successful probe of this revision can identify an absolute stream.
pub async fn selected_audio(
    pool: &SqlitePool,
    item: ItemId,
    index: i64,
    mtime: i64,
    size: i64,
) -> Result<Option<(Option<String>, Option<i64>)>, ModelError> {
    let row = sqlx::query!(
        "SELECT a.codec, a.channels FROM media_audio_tracks a \
         JOIN media_probe_state p ON p.media_item_id = a.media_item_id \
         WHERE a.media_item_id = ?1 AND a.track_index = ?2 AND p.state = 'ok' \
           AND p.source_mtime = ?3 AND p.source_size = ?4",
        item,
        index,
        mtime,
        size
    )
    .fetch_optional(pool)
    .await?;
    Ok(row.map(|r| (r.codec, r.channels)))
}

/// Find all probed audio tracks for a media item, ordered by track index.
pub async fn find_audio_tracks_by_media_item_id(
    pool: &SqlitePool,
    media_item_id: ItemId,
) -> Result<Vec<MediaAudioTrack>, ModelError> {
    sqlx::query_as!(
        MediaAudioTrack,
        "SELECT id AS \"id!: MediaAudioTrackId\", \
                media_item_id AS \"media_item_id!: ItemId\", \
                track_index AS \"track_index!: i64\", \
                codec AS \"codec?: String\", \
                language AS \"language?: String\", \
                channels AS \"channels?: i64\", \
                title, is_default AS \"is_default!: bool\", \
                commentary AS \"commentary!: bool\", visual_impaired AS \"visual_impaired!: bool\", \
                created_at AS \"created_at!: i64\" \
         FROM media_audio_tracks WHERE media_item_id = ?1 \
         ORDER BY track_index",
        media_item_id
    )
    .fetch_all(pool)
    .await
    .map_err(ModelError::from)
}
