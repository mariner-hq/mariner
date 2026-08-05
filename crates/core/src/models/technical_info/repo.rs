use super::model::{MediaAudioTrack, MediaSubtitleTrack, MediaTechnicalInfo};
use crate::domain::{ItemId, MediaAudioTrackId, MediaSubtitleTrackId, MediaTechnicalInfoId};
use crate::models::error::ModelError;
use crate::probe::ProbedTechnicalInfo;
use sqlx::SqlitePool;

// ---------------------------------------------------------------------------
// MediaTechnicalInfo repository functions
// ---------------------------------------------------------------------------

/// Store a probed file's technical data for a media item.
///
/// Writes the summary row into `media_technical_info` (upsert on
/// `media_item_id` — re-probing updates the existing row, preserving its
/// `created_at`) and replaces all audio/subtitle track rows for the item, so
/// re-probing never duplicates rows. All writes happen in a single
/// transaction — a partial failure rolls back the whole probe result.
///
/// `probed` is the output of [`crate::probe::probe_file`] (or a parsed
/// fixture in tests).
pub async fn store_probe_result(
    pool: &SqlitePool,
    media_item_id: ItemId,
    probed: &ProbedTechnicalInfo,
) -> Result<MediaTechnicalInfo, ModelError> {
    let now = crate::util::now_secs()?;

    let mut tx = pool
        .begin()
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    let id = MediaTechnicalInfoId::new();
    let info = sqlx::query_as::<_, MediaTechnicalInfo>(
        "INSERT INTO media_technical_info \
             (id, media_item_id, container, video_codec, audio_codec, \
              resolution_width, resolution_height, duration_seconds, \
              created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10) \
             ON CONFLICT(media_item_id) DO UPDATE SET \
             container = excluded.container, \
             video_codec = excluded.video_codec, \
             audio_codec = excluded.audio_codec, \
             resolution_width = excluded.resolution_width, \
             resolution_height = excluded.resolution_height, \
             duration_seconds = excluded.duration_seconds, \
             updated_at = excluded.updated_at \
             RETURNING id, media_item_id, container, video_codec, audio_codec, \
                       resolution_width, resolution_height, duration_seconds, \
                       created_at, updated_at",
    )
    .bind(id)
    .bind(&media_item_id)
    .bind(&probed.container)
    .bind(&probed.video_codec)
    .bind(&probed.audio_codec)
    .bind(probed.resolution_width)
    .bind(probed.resolution_height)
    .bind(probed.duration_seconds)
    .bind(now)
    .bind(now)
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    // Replace track rows: stale tracks from a previous probe of the same file
    // are removed before the fresh ones are inserted. The summary row's
    // upsert keeps its created_at; track rows carry no identity beyond the
    // probe itself, so delete-and-reinsert loses nothing.
    sqlx::query("DELETE FROM media_audio_tracks WHERE media_item_id = ?1")
        .bind(&media_item_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    for track in &probed.audio_tracks {
        sqlx::query(
            "INSERT INTO media_audio_tracks \
                 (id, media_item_id, track_index, codec, language, channels, created_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        )
        .bind(MediaAudioTrackId::new())
        .bind(&media_item_id)
        .bind(track.track_index)
        .bind(&track.codec)
        .bind(&track.language)
        .bind(track.channels)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    }

    sqlx::query("DELETE FROM media_subtitle_tracks WHERE media_item_id = ?1")
        .bind(&media_item_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    for track in &probed.subtitle_tracks {
        sqlx::query(
            "INSERT INTO media_subtitle_tracks \
                 (id, media_item_id, track_index, codec, language, created_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )
        .bind(MediaSubtitleTrackId::new())
        .bind(&media_item_id)
        .bind(track.track_index)
        .bind(&track.codec)
        .bind(&track.language)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    }

    tx.commit()
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(info)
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
        "SELECT id, media_item_id, container, video_codec, audio_codec, \
                    resolution_width, resolution_height, duration_seconds, \
                    created_at, updated_at \
             FROM media_technical_info WHERE media_item_id = ?1",
    )
    .bind(media_item_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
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

/// Find all probed subtitle tracks for a media item, ordered by track index.
pub async fn find_subtitle_tracks_by_media_item_id(
    pool: &SqlitePool,
    media_item_id: ItemId,
) -> Result<Vec<MediaSubtitleTrack>, ModelError> {
    sqlx::query_as::<_, MediaSubtitleTrack>(
        "SELECT id, media_item_id, track_index, codec, language, created_at \
             FROM media_subtitle_tracks WHERE media_item_id = ?1 \
             ORDER BY track_index",
    )
    .bind(media_item_id)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}
