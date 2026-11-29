//! Technical-info service — an item's probed container/codec data.
//!
//! One business capability: reading the probe result (summary row plus audio
//! and subtitle tracks) for a single item, optionally enqueueing a lazy probe
//! when the item has not been probed yet. Populated by the enrichment
//! pipeline's probe phase; absent (not yet probed) is a normal state, not an
//! error. The service owns the read and the follow-up probe request; it never
//! owns the probe pipeline itself ([`crate::services::probe`]).

use crate::parental::ContentRestriction;
use crate::services::access;
use crate::services::parental::assert_item_viewable;
use crate::services::probe::{ProbeTask, ProbeWorkerPool};
use crate::services::ServiceError;
use crate::{ItemId, UserId};
use mariner_db::models::error::ModelError;
use mariner_db::models::media_item;
use mariner_db::models::subtitle::{self, Subtitle};
use mariner_db::models::technical_info::{self, MediaAudioTrack, MediaTechnicalInfo};
use sqlx::SqlitePool;

/// An item's probed technical data, ready for DTO mapping.
#[derive(Debug, Clone)]
pub struct TechnicalInfoDetail {
    /// The summary `media_technical_info` row.
    pub summary: MediaTechnicalInfo,
    /// Probed audio streams, ordered by track index.
    pub audio_tracks: Vec<MediaAudioTrack>,
    /// Probed subtitle streams (unified `subtitles` rows, source `embedded`),
    /// ordered by track index.
    pub subtitle_tracks: Vec<Subtitle>,
}

/// Technical-info read capability for a single media item.
#[derive(Clone)]
pub struct TechnicalInfoService {
    pool: SqlitePool,
}

impl TechnicalInfoService {
    /// Create a technical-info service backed by the given pool.
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// Get an item's probed technical data: the summary row plus audio and
    /// subtitle tracks.
    ///
    /// Returns `None` when the item exists but has not been probed yet —
    /// absence is a normal state, not an error. A nonexistent item id yields
    /// `ModelError::MediaItemNotFound` (404). A `restriction` reports
    /// restricted items as not found.
    pub async fn get_technical_info(
        &self,
        item_id: ItemId,
        restriction: Option<&ContentRestriction>,
        viewer: Option<UserId>,
        is_admin: bool,
    ) -> Result<Option<TechnicalInfoDetail>, ServiceError> {
        assert_item_viewable(&self.pool, restriction, item_id.clone()).await?;
        let item = media_item::find_by_id(&self.pool, item_id.clone()).await?;
        if let Some(viewer) = &viewer {
            if !access::can_access_library(&self.pool, is_admin, viewer, &item.library_id).await? {
                return Err(ModelError::MediaItemNotFound(item_id.to_string()).into());
            }
        }

        // Sequential to stay inside the two-connection read budget: this is a
        // single-item detail path, so three concurrent queries would starve
        // other requests for no meaningful latency win.
        let summary =
            technical_info::find_optional_by_media_item_id(&self.pool, item_id.clone()).await?;
        let audio_tracks =
            technical_info::find_audio_tracks_by_media_item_id(&self.pool, item_id.clone()).await?;
        let subtitle_tracks = subtitle::find_embedded_by_media_item_id(&self.pool, item_id).await?;

        Ok(summary.map(|summary| TechnicalInfoDetail {
            summary,
            audio_tracks,
            subtitle_tracks,
        }))
    }

    /// Technical info for an item, with lazy-probe enqueue when not yet probed.
    ///
    /// Behaves identically to [`get_technical_info`](Self::get_technical_info)
    /// but when the item has no stored probe data and a probe worker pool is
    /// available, looks up the item's path/mtime and enqueues a probe task
    /// for eventual ffprobe. Returns the same `None` response — the probe
    /// will populate data for the next request.
    pub async fn get_technical_info_or_request_probe(
        &self,
        item_id: ItemId,
        restriction: Option<&ContentRestriction>,
        viewer: Option<UserId>,
        is_admin: bool,
        probe_pool: Option<&ProbeWorkerPool>,
    ) -> Result<Option<TechnicalInfoDetail>, ServiceError> {
        let detail = self
            .get_technical_info(item_id.clone(), restriction, viewer, is_admin)
            .await?;
        if detail.is_none() {
            if let Some(probe) = probe_pool {
                if let Ok(item) = media_item::find_by_id(&self.pool, item_id).await {
                    probe
                        .enqueue(vec![ProbeTask {
                            library_id: item.library_id,
                            item_id: item.id,
                            path: item.path,
                            mtime: item.mtime,
                            generation: 0,
                        }])
                        .await;
                }
            }
        }
        Ok(detail)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{now_secs, test_db};
    use crate::{
        LibraryType, NewMediaItem, ProbedAudioTrack, ProbedSubtitleTrack, ProbedTechnicalInfo,
    };

    /// The technical-info capability still returns the summary row plus the
    /// probed audio and subtitle tracks.
    #[tokio::test]
    async fn technical_read_returns_summary_and_tracks() {
        let db = test_db().await;
        let t = now_secs();
        let lib =
            crate::test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;
        let item = mariner_db::models::media_item::insert(
            &db.handle,
            &NewMediaItem::builder()
                .library_id(lib.id)
                .path("/movies/technical.mkv".to_owned())
                .size(1_000)
                .mtime(t)
                .season_id(None)
                .episode_number(None)
                .album_id(None)
                .track_number(None)
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("valid NewMediaItem"),
        )
        .await
        .expect("seed item");

        technical_info::store_probe_result(
            &db.pool,
            &db.handle,
            item.id.clone(),
            &ProbedTechnicalInfo {
                container: Some("matroska".to_owned()),
                video_codec: Some("h264".to_owned()),
                audio_codec: Some("aac".to_owned()),
                resolution_width: Some(1920),
                resolution_height: Some(1080),
                duration_seconds: Some(8888.0),
                audio_tracks: vec![ProbedAudioTrack {
                    track_index: 1,
                    codec: Some("aac".to_owned()),
                    language: Some("eng".to_owned()),
                    channels: Some(6),
                }],
                subtitle_tracks: vec![ProbedSubtitleTrack {
                    track_index: 1,
                    codec: Some("subrip".to_owned()),
                    language: Some("eng".to_owned()),
                    ..Default::default()
                }],
                chapters: vec![],
                ..Default::default()
            },
        )
        .await
        .expect("store probe result");

        let service = TechnicalInfoService::new(db.pool.clone());
        let detail = service
            .get_technical_info(item.id.clone(), None, None, false)
            .await
            .expect("get_technical_info")
            .expect("probed item has a detail");

        assert_eq!(detail.summary.container.as_deref(), Some("matroska"));
        assert_eq!(detail.summary.video_codec.as_deref(), Some("h264"));
        assert_eq!(detail.summary.duration_seconds, Some(8888.0));
        assert_eq!(detail.audio_tracks.len(), 1);
        assert_eq!(detail.subtitle_tracks.len(), 1);
    }
}
