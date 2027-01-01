//! Technical-info service — an item's probed container/codec data: the read plus
//! the lazy probe request. Absence (not yet probed) is a normal state, not an
//! error, and the probe pipeline itself lives in [`crate::services::probe`].

use crate::parental::ContentRestriction;
use crate::services::ServiceError;
use crate::services::access;
use crate::services::parental::assert_item_viewable;
use crate::services::probe_state::{
    ProbeStatus, ProbeStatusView, effective_probe_status, on_demand_probe_allowed,
};
use crate::services::{ProbeInput, ProbeService};
use crate::{ItemId, UserId};
use mariner_db::models::error::ModelError;
use mariner_db::models::media_item::{self, MediaItem};
use mariner_db::models::probe_state::{self, MediaProbeState};
use mariner_db::models::subtitle::{self, Subtitle};
use mariner_db::models::technical_info::{self, MediaAudioTrack, MediaTechnicalInfo};
use sqlx::SqlitePool;

/// An item's technical data and probe verdict, ready for DTO mapping.
#[derive(Debug, Clone)]
pub struct TechnicalInfoDetail {
    /// The summary; absent unless the verdict is `ok`.
    pub summary: Option<MediaTechnicalInfo>,
    /// Probed audio streams, ordered by track index.
    pub audio_tracks: Vec<MediaAudioTrack>,
    /// Embedded subtitle rows, ordered by track index.
    pub subtitle_tracks: Vec<Subtitle>,
    /// The last probe verdict for the current file version.
    pub probe: ProbeStatusView,
}

/// Technical-info read capability for a single media item.
#[derive(Clone)]
pub struct TechnicalInfoService {
    pool: SqlitePool,
    /// Whether boot probes found an HDR/10-bit output path.
    hdr_output_available: bool,
    /// Best available HDR output codec label (`hevc`/`av1`), if any.
    hdr_output_codec: Option<String>,
}

/// Capabilities available to this viewer. Guests use the default capabilities.
#[derive(Default)]
pub struct ViewerPlayback {
    pub hdr_output_available: bool,
    pub hdr_output_codec: Option<String>,
    pub preferred_audio_index: Option<i64>,
    pub hls_audio_selection: bool,
}

impl TechnicalInfoService {
    /// Resolve once per launch; transport requests name the exact chosen stream.
    pub async fn viewer_playback(
        &self,
        profiles: &crate::services::ProfileService,
        profile: mariner_types::ProfileId,
        tracks: &[MediaAudioTrack],
    ) -> Result<ViewerPlayback, ServiceError> {
        let preference = if tracks.len() > 1 {
            profiles
                .preference_value(profile, crate::preferences::PREFERRED_AUDIO_LANGUAGE_KEY)
                .await?
        } else {
            None
        };
        Ok(ViewerPlayback {
            hdr_output_available: self.hdr_output_available(),
            hdr_output_codec: self.hdr_output_codec().map(str::to_owned),
            hls_audio_selection: true,
            preferred_audio_index: select_audio_track(
                tracks,
                preference.as_ref().and_then(serde_json::Value::as_str),
            ),
        })
    }

    pub fn new(pool: SqlitePool) -> Self {
        Self {
            pool,
            hdr_output_available: false,
            hdr_output_codec: None,
        }
    }

    /// Attach the boot-resolved HDR output capability for technical-info reads.
    pub fn with_hdr_output(mut self, available: bool, codec: Option<String>) -> Self {
        self.hdr_output_available = available;
        self.hdr_output_codec = codec;
        self
    }

    /// Whether this server can produce an HDR/10-bit output.
    pub fn hdr_output_available(&self) -> bool {
        self.hdr_output_available
    }

    /// Best available HDR output codec label.
    pub fn hdr_output_codec(&self) -> Option<&str> {
        self.hdr_output_codec.as_deref()
    }

    /// Get the item's technical data and probe verdict. Missing or restricted
    /// ids are `MediaItemNotFound`.
    pub async fn get_technical_info(
        &self,
        item_id: ItemId,
        restriction: Option<&ContentRestriction>,
        viewer: Option<UserId>,
        is_admin: bool,
    ) -> Result<TechnicalInfoDetail, ServiceError> {
        Ok(self.load(item_id, restriction, viewer, is_admin).await?.1)
    }

    /// Read the detail and enqueue a probe when the verdict is pending and not
    /// terminally failed for this file.
    pub async fn get_technical_info_or_request_probe(
        &self,
        item_id: ItemId,
        restriction: Option<&ContentRestriction>,
        viewer: Option<UserId>,
        is_admin: bool,
        probe: Option<&ProbeService>,
    ) -> Result<TechnicalInfoDetail, ServiceError> {
        let (item, detail, state) = self.load(item_id, restriction, viewer, is_admin).await?;
        if detail.probe.status == ProbeStatus::Pending
            && let Some(probe) = probe
            && on_demand_probe_allowed(state.as_ref(), item.mtime, item.size)
        {
            probe
                .enqueue_probes(vec![ProbeInput {
                    library_id: item.library_id,
                    item_id: item.id,
                    path: item.path,
                    mtime: item.mtime,
                    size: item.size,
                }])
                .await;
        }
        Ok(detail)
    }

    async fn load(
        &self,
        item_id: ItemId,
        restriction: Option<&ContentRestriction>,
        viewer: Option<UserId>,
        is_admin: bool,
    ) -> Result<(MediaItem, TechnicalInfoDetail, Option<MediaProbeState>), ServiceError> {
        assert_item_viewable(&self.pool, restriction, item_id.clone()).await?;
        let item = media_item::find_by_id(&self.pool, item_id.clone()).await?;
        if let Some(viewer) = &viewer
            && !access::can_access_library(&self.pool, is_admin, viewer, &item.library_id).await?
        {
            return Err(ModelError::MediaItemNotFound(item_id.to_string()).into());
        }

        // Sequential to stay inside the two-connection read budget: concurrent
        // reads on a single-item path would starve other requests.
        let summary =
            technical_info::find_optional_by_media_item_id(&self.pool, item_id.clone()).await?;
        let state = probe_state::find_by_media_item_id(&self.pool, item_id.clone()).await?;
        let summary_present = summary.is_some();
        let summary_fresh = summary
            .as_ref()
            .is_some_and(|summary| summary.updated_at >= item.mtime);
        let probe = effective_probe_status(
            state.as_ref(),
            item.mtime,
            item.size,
            summary_present,
            summary_fresh,
        );

        let (summary, audio_tracks, subtitle_tracks) = if probe.status == ProbeStatus::Ok {
            let audio_tracks =
                technical_info::find_audio_tracks_by_media_item_id(&self.pool, item_id.clone())
                    .await?;
            let subtitle_tracks =
                subtitle::find_embedded_by_media_item_id(&self.pool, item_id).await?;
            (summary, audio_tracks, subtitle_tracks)
        } else {
            (None, Vec::new(), Vec::new())
        };

        Ok((
            item,
            TechnicalInfoDetail {
                summary,
                audio_tracks,
                subtitle_tracks,
                probe,
            },
            state,
        ))
    }
}

fn select_audio_track(tracks: &[MediaAudioTrack], preference: Option<&str>) -> Option<i64> {
    // Exclusions rank alternatives. A sole stream remains the only playable choice.
    if let [only] = tracks {
        return Some(only.track_index);
    }
    let language = preference.and_then(mariner_types::normalize_language);
    tracks
        .iter()
        .filter(|track| {
            if track.commentary || track.visual_impaired {
                return false;
            }
            let title = track.title.as_deref().unwrap_or_default().to_lowercase();
            ![
                "commentary",
                "audio description",
                "descriptive audio",
                "described video",
            ]
            .iter()
            .any(|label| title.contains(label))
        })
        .min_by_key(|track| {
            let matches = language.is_some()
                && track
                    .language
                    .as_deref()
                    .and_then(mariner_types::normalize_language)
                    == language;
            (!matches, !track.is_default, track.track_index)
        })
        .map(|track| track.track_index)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{now_secs, test_db};
    use crate::{
        LibraryType, NewMediaItem, ProbedAudioTrack, ProbedSubtitleTrack, ProbedTechnicalInfo,
    };

    #[tokio::test]
    async fn a_terminal_probe_is_not_enqueued_again_until_the_file_changes() {
        let db = test_db().await;
        let t = now_secs();
        let lib = crate::test_support::seed_library(
            &db.handle,
            "Movies probe gate",
            LibraryType::Movie,
            "",
        )
        .await;
        let item = mariner_db::models::media_item::insert(
            &db.handle,
            &NewMediaItem::builder()
                .library_id(lib.id)
                .path("/movies/gate.mkv".to_owned())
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
        mariner_db::models::probe_state::record_probe_failure(
            &db.pool,
            &db.handle,
            item.id.clone(),
            item.mtime,
            item.size,
            crate::PROBE_VERSION,
            "ffprobe failed (exit status: 1)",
        )
        .await
        .expect("record probe failure");

        let registry = crate::services::ExecutorRegistry::from_jobs(vec![
            crate::services::Job::new(crate::services::PROBE_JOB_KIND, "Technical probe")
                .queue(crate::services::QueuePolicy::new())
                .on(|_ctx| async { Ok(crate::services::JobOutcome::default()) })
                .executor(),
        ]);
        let queue = crate::services::QueueService::new(db.pool.clone(), registry)
            .with_write_actor(db.handle.clone());
        let probe = ProbeService::new_for_test(db.pool.clone(), 1, db.handle.clone())
            .await
            .with_queue(queue);
        let service = TechnicalInfoService::new(db.pool.clone());

        let detail = service
            .get_technical_info_or_request_probe(item.id.clone(), None, None, false, Some(&probe))
            .await
            .expect("technical info");
        assert_eq!(detail.probe.status, crate::services::ProbeStatus::Failed);
        assert!(detail.summary.is_none());
        assert!(
            !probe_job_exists(&db.pool, &item.id).await,
            "a terminal failure for the current file must not be re-enqueued"
        );

        mariner_db::models::media_item::update_size_mtime(
            &db.pool,
            &db.handle,
            &mariner_db::models::media_item::UpdateSizeMtime {
                id: item.id.clone(),
                size: item.size + 1,
                mtime: item.mtime + 1,
            },
        )
        .await
        .expect("replace the file");

        let detail = service
            .get_technical_info_or_request_probe(item.id.clone(), None, None, false, Some(&probe))
            .await
            .expect("technical info");
        assert_eq!(detail.probe.status, crate::services::ProbeStatus::Pending);
        assert!(
            probe_job_exists(&db.pool, &item.id).await,
            "a changed file must get a fresh attempt"
        );
    }

    async fn probe_job_exists(pool: &sqlx::SqlitePool, item_id: &ItemId) -> bool {
        let jobs = mariner_db::models::job::list(
            pool,
            &mariner_db::models::job::JobFilter {
                kind: Some(crate::services::PROBE_JOB_KIND.to_owned()),
                ..Default::default()
            },
        )
        .await
        .expect("list jobs");
        jobs.iter()
            .any(|job| job.subject.as_deref() == Some(item_id.to_string().as_str()))
    }

    /// Reads the summary row plus audio and subtitle tracks.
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
                    ..Default::default()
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
            .expect("get_technical_info");

        let summary = detail.summary.as_ref().expect("probed item has a summary");
        assert_eq!(summary.container.as_deref(), Some("matroska"));
        assert_eq!(summary.video_codec.as_deref(), Some("h264"));
        assert_eq!(summary.duration_seconds, Some(8888.0));
        assert_eq!(detail.probe.status, ProbeStatus::Ok);
        assert_eq!(detail.audio_tracks.len(), 1);
        let mut tracks = detail.audio_tracks;
        let mut french = tracks[0].clone();
        french.track_index = 7;
        french.language = Some("fre".into());
        tracks.push(french);
        assert_eq!(super::select_audio_track(&tracks, Some("fr-CA")), Some(7));
        assert_eq!(super::select_audio_track(&tracks, Some("es")), Some(1));
        tracks[1].is_default = true;
        assert_eq!(super::select_audio_track(&tracks, None), Some(7));
        tracks[1].visual_impaired = true;
        assert_eq!(super::select_audio_track(&tracks, Some("fra")), Some(1));
        assert_eq!(super::select_audio_track(&tracks[1..], None), Some(7));
        tracks[1].visual_impaired = false;
        tracks[1].commentary = true;
        assert_eq!(super::select_audio_track(&tracks[1..], Some("en")), Some(7));
        assert_eq!(super::select_audio_track(&tracks, Some("fr")), Some(1));
        assert_eq!(super::select_audio_track(&[], None), None);
        assert_eq!(detail.subtitle_tracks.len(), 1);
    }
}
