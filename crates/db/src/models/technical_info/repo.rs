use super::model::{MediaAudioTrack, MediaTechnicalInfo};
use crate::ItemId;
use crate::models::error::ModelError;
use mariner_types::ProbedTechnicalInfo;
use sqlx::SqlitePool;
use std::collections::HashMap;

/// Store a probed file's technical data for a media item.
///
/// Writes the summary row into `media_technical_info` (upsert on
/// `media_item_id` — re-probing updates the existing row, preserving its
/// `created_at`) and replaces the audio/subtitle track rows for the item, so
/// re-probing never duplicates rows. All writes happen in a single
/// transaction — a partial failure rolls back the whole probe result.
///
/// `probed` is the output of [`mariner_media::probe::probe_file`] (or a parsed
/// fixture in tests).
// Used by the api crate's tests via the test-utils feature.
#[cfg_attr(not(feature = "test-utils"), allow(dead_code))]
pub async fn store_probe_result(
    pool: &SqlitePool,
    write_actor: &crate::write_actor::WriteActorHandle,
    media_item_id: ItemId,
    probed: &ProbedTechnicalInfo,
) -> Result<MediaTechnicalInfo, ModelError> {
    let library_id =
        crate::models::media_item::find_library_id(pool, media_item_id.clone()).await?;

    let (tx, rx) = tokio::sync::oneshot::channel();
    write_actor
        .send_low(crate::write_actor::WriteCommand::ProbeItem {
            item_id: media_item_id.clone(),
            library_id,
            probed: Box::new(probed.clone()),
            reply: tx,
        })
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    rx.await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    find_optional_by_media_item_id(pool, media_item_id.clone())
        .await?
        .ok_or_else(|| ModelError::MediaItemNotFound(media_item_id.to_string()))
}

/// Find the summary technical row for a media item, if one has been probed.
///
/// Absence is a normal state (the item has not been probed yet) — not an
/// error, matching the cache-lookup convention of `media_metadata`'s
/// `find_optional_by_media_item_id`.
pub async fn find_optional_by_media_item_id(
    pool: &SqlitePool,
    media_item_id: ItemId,
) -> Result<Option<MediaTechnicalInfo>, ModelError> {
    sqlx::query_as::<_, MediaTechnicalInfo>(
        "SELECT id, media_item_id, container, video_codec, video_profile, \
                    video_pix_fmt, color_transfer, color_primaries, \
                    audio_codec, audio_channels, audio_sample_rate, \
                    resolution_width, resolution_height, video_frame_rate, duration_seconds, \
                    created_at, updated_at \
             FROM media_technical_info WHERE media_item_id = ?1",
    )
    .bind(media_item_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Load the summary technical rows for many media items in one query, keyed
/// by item.
///
/// Batched counterpart of [`find_optional_by_media_item_id`] — the marker
/// pipeline reads a whole season's technical rows without issuing one query
/// per episode. Items that have not been probed are simply absent from the
/// returned map (absence still means "no probe", not an error). Returns an
/// empty map when `media_item_ids` is empty — no query is executed.
pub async fn find_for_items_batch(
    pool: &SqlitePool,
    media_item_ids: &[ItemId],
) -> Result<HashMap<ItemId, MediaTechnicalInfo>, ModelError> {
    if media_item_ids.is_empty() {
        return Ok(HashMap::new());
    }

    // SQLite's default host-parameter limit is 999; chunk well below it so a
    // large season batch cannot fail with "too many SQL variables".
    const CHUNK: usize = 500;
    let mut by_item = HashMap::with_capacity(media_item_ids.len());
    for chunk in media_item_ids.chunks(CHUNK) {
        let mut builder = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
            "SELECT id, media_item_id, container, video_codec, video_profile, \
                    video_pix_fmt, color_transfer, color_primaries, \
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
            .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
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
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}
