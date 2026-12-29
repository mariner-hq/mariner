use super::*;

use mariner_core::MediaAudioTrack;
use mariner_core::PlaybackState;
use mariner_core::Subtitle;
use mariner_core::services::{HlsSessionInfo, TechnicalInfoDetail, TrickplayGenerateReport};
use serde::Deserialize;
use serde::Serialize;
use utoipa::ToSchema;

#[derive(Serialize, ToSchema)]
pub struct DownloadReadinessResponse {
    /// Bearer for the corresponding readiness GET only. Never put it in a URL.
    pub token: String,
    /// Unix seconds. Session revocation, restart or explicit revocation can end it earlier.
    pub expires_at: i64,
}

#[derive(Serialize, ToSchema)]
pub struct DownloadTicketResponse {
    /// Bearer for the corresponding transfer GET only. Never put it in a URL.
    pub token: String,
    /// Unix seconds. Session revocation, restart or explicit revocation can end it earlier.
    pub expires_at: i64,
    /// Quoted lowercase SHA-256 of the entire attachment. Send verbatim in If-Match.
    pub etag: String,
    pub file_size: i64,
}

/// Schema-only marker: the response is a binary stream, never a JSON array.
#[derive(ToSchema)]
#[schema(value_type = String, format = Binary)]
pub struct AttachmentBytes(pub Vec<u8>);

impl DownloadTicketResponse {
    pub fn from_ticket(
        ticket: mariner_core::services::download::transfer::Ticket,
    ) -> Result<Self, DownloadReadinessResponse> {
        match ticket.etag {
            Some(etag) => Ok(Self {
                token: ticket.token,
                expires_at: ticket.expires_at,
                etag,
                file_size: ticket.file_size,
            }),
            None => Err(DownloadReadinessResponse {
                token: ticket.token,
                expires_at: ticket.expires_at,
            }),
        }
    }
}

/// One probed audio stream as exposed over the API.
#[derive(Debug, Serialize, ToSchema)]
pub struct AudioTrackResponse {
    pub track_index: i64,
    pub codec: Option<String>,
    pub language: Option<String>,
    pub channels: Option<i64>,
}

/// One probed subtitle stream as exposed over the API (from the unified
/// `subtitles` table, source `embedded`).
#[derive(Debug, Serialize, ToSchema)]
pub struct SubtitleTrackResponse {
    pub track_index: i64,
    /// Normalized format (`srt`/`ass`/`vtt`) or the raw codec for unsupported
    /// formats.
    pub format: String,
    pub language: Option<String>,
    pub title: Option<String>,
    pub forced: bool,
    pub is_default: bool,
    pub hearing_impaired: bool,
}

/// A media item's probed technical summary.
///
/// All fields are nullable because a music file has no video stream, a video
/// may have no audio stream, and ffprobe can omit fields.
#[derive(Debug, Serialize, ToSchema)]
pub struct TechnicalSummaryResponse {
    pub container: Option<String>,
    pub video_codec: Option<String>,
    pub video_profile: Option<String>,
    pub video_pix_fmt: Option<String>,
    pub color_transfer: Option<String>,
    pub color_primaries: Option<String>,
    pub color_space: Option<String>,
    pub color_range: Option<String>,
    pub mastering_display: Option<String>,
    pub max_content_light_level: Option<i64>,
    pub max_frame_average_light_level: Option<i64>,
    pub dolby_vision_profile: Option<i64>,
    pub dolby_vision_level: Option<i64>,
    pub audio_codec: Option<String>,
    pub audio_channels: Option<i64>,
    pub audio_sample_rate: Option<i64>,
    pub resolution_width: Option<i64>,
    pub resolution_height: Option<i64>,
    /// Average frame rate of the primary video stream, e.g. 23.976.
    pub video_frame_rate: Option<f64>,
    pub duration_seconds: Option<f64>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// An item's probed data and last probe verdict. `summary` is present only for
/// an `ok` verdict; a pending or failed probe has no trustworthy summary.
#[derive(Debug, Serialize, ToSchema)]
pub struct TechnicalInfoResponse {
    /// The summary; absent unless the verdict is `ok`.
    pub summary: Option<TechnicalSummaryResponse>,
    /// `pending`, `ok`, or `failed` (terminal for this file).
    pub probe_state: ProbeStateResponse,
    /// Whether the primary video stream is HDR (PQ/HLG or Dolby Vision).
    pub source_hdr: bool,
    /// Whether the primary video stream is higher than 8-bit depth.
    pub high_bit_depth: bool,
    /// Whether the server has a passing HDR/10-bit output path.
    pub hdr_output_available: bool,
    /// Best available HDR output codec (`hevc`/`av1`), when available.
    pub hdr_output_codec: Option<String>,
    /// The raw probe error, admin-only because ffprobe stderr carries paths.
    pub probe_error: Option<String>,
    /// Consecutive failures for the current file version.
    pub probe_attempts: i64,
    #[schema(required)]
    pub audio_tracks: Vec<AudioTrackResponse>,
    #[schema(required)]
    pub subtitle_tracks: Vec<SubtitleTrackResponse>,
}

/// The probe verdict for the current file version.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProbeStateResponse {
    Pending,
    Ok,
    Failed,
}

impl From<mariner_core::services::ProbeStatus> for ProbeStateResponse {
    fn from(status: mariner_core::services::ProbeStatus) -> Self {
        match status {
            mariner_core::services::ProbeStatus::Pending => Self::Pending,
            mariner_core::services::ProbeStatus::Ok => Self::Ok,
            mariner_core::services::ProbeStatus::Failed => Self::Failed,
        }
    }
}

impl TechnicalInfoResponse {
    /// Attach server-wide HDR output capability (from boot probes).
    pub fn with_hdr_output(mut self, available: bool, codec: Option<String>) -> Self {
        self.hdr_output_available = available;
        self.hdr_output_codec = codec;
        self
    }

    /// `include_error` gates the raw probe error (admins only); state and
    /// attempts are safe for every viewer.
    pub fn from_detail(detail: &TechnicalInfoDetail, include_error: bool) -> Self {
        TechnicalInfoResponse {
            summary: detail
                .summary
                .as_ref()
                .map(TechnicalSummaryResponse::from_summary),
            probe_state: ProbeStateResponse::from(detail.probe.status),
            source_hdr: detail
                .summary
                .as_ref()
                .is_some_and(|summary| summary.is_hdr()),
            high_bit_depth: detail
                .summary
                .as_ref()
                .is_some_and(|summary| summary.is_high_bit_depth()),
            hdr_output_available: false,
            hdr_output_codec: None,
            probe_error: detail.probe.error.clone().filter(|_| include_error),
            probe_attempts: detail.probe.attempts,
            audio_tracks: detail
                .audio_tracks
                .iter()
                .map(AudioTrackResponse::from_track)
                .collect(),
            subtitle_tracks: detail
                .subtitle_tracks
                .iter()
                .map(SubtitleTrackResponse::from_subtitle)
                .collect(),
        }
    }
}

impl TechnicalSummaryResponse {
    /// Map a probed technical row to the wire summary.
    pub fn from_summary(summary: &mariner_core::MediaTechnicalInfo) -> Self {
        TechnicalSummaryResponse {
            container: summary.container.clone(),
            video_codec: summary.video_codec.clone(),
            video_profile: summary.video_profile.clone(),
            video_pix_fmt: summary.video_pix_fmt.clone(),
            color_transfer: summary.color_transfer.clone(),
            color_primaries: summary.color_primaries.clone(),
            color_space: summary.color_space.clone(),
            color_range: summary.color_range.clone(),
            mastering_display: summary.mastering_display.clone(),
            max_content_light_level: summary.max_content_light_level,
            max_frame_average_light_level: summary.max_frame_average_light_level,
            dolby_vision_profile: summary.dolby_vision_profile,
            dolby_vision_level: summary.dolby_vision_level,
            audio_codec: summary.audio_codec.clone(),
            audio_channels: summary.audio_channels,
            audio_sample_rate: summary.audio_sample_rate,
            resolution_width: summary.resolution_width,
            resolution_height: summary.resolution_height,
            video_frame_rate: summary.video_frame_rate,
            duration_seconds: summary.duration_seconds,
            created_at: summary.created_at,
            updated_at: summary.updated_at,
        }
    }
}

impl AudioTrackResponse {
    /// Build an `AudioTrackResponse` from a domain track row.
    pub fn from_track(track: &MediaAudioTrack) -> Self {
        AudioTrackResponse {
            track_index: track.track_index,
            codec: track.codec.clone(),
            language: track.language.clone(),
            channels: track.channels,
        }
    }
}

impl SubtitleTrackResponse {
    /// Build a `SubtitleTrackResponse` from a unified subtitle row.
    pub fn from_subtitle(track: &Subtitle) -> Self {
        SubtitleTrackResponse {
            track_index: track.track_index.unwrap_or_default(),
            format: track.format.clone(),
            language: track.language.clone(),
            title: track.title.clone(),
            forced: track.forced,
            is_default: track.is_default,
            hearing_impaired: track.hearing_impaired,
        }
    }
}

/// One discoverable subtitle track as exposed over the API.
///
/// Server-side cache paths (`file_path` / `converted_path`) are deliberately
/// not exposed — they leak the server's filesystem layout. Clients list
/// tracks, then fetch a track's WebVTT via `GET /items/{id}/subtitles/{id}`.
#[derive(Debug, Serialize, ToSchema)]
pub struct SubtitleResponse {
    pub id: String,
    pub media_item_id: String,
    /// ISO 639 code (lowercased); `null` when unknown or unrecognized.
    pub language: Option<String>,
    /// Human-readable title (stream tag or provider release name), if any.
    pub title: Option<String>,
    /// `srt` / `ass` / `vtt`, or the raw codec for unsupported formats
    /// (e.g. `hdmv_pgs_subtitle` — listed but not servable as WebVTT).
    pub format: String,
    /// `embedded` (in the container), `external` (sidecar file), or
    /// `downloaded` (provider-fetched, cached on disk).
    pub source: String,
    /// True when the format can be served as WebVTT. Bitmap subtitles are
    /// listed but `false`.
    pub servable: bool,
    /// True when an embedded bitmap subtitle track (PGS/DVD) can be burned into
    /// an HLS transcode or prepared download copy instead of served as WebVTT.
    pub burnable: bool,
    /// Forced tracks are shown even when subtitles are off.
    pub forced: bool,
    /// The player should enable this track by default.
    pub is_default: bool,
    /// Hearing-impaired / SDH track.
    pub hearing_impaired: bool,
    /// ffprobe stream index for embedded tracks; `null` for sidecars.
    pub track_index: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

impl SubtitleResponse {
    /// Build a `SubtitleResponse` from a domain track row.
    pub fn from_subtitle(track: &Subtitle) -> Self {
        SubtitleResponse {
            id: track.id.to_string(),
            media_item_id: track.media_item_id.to_string(),
            language: track.language.clone(),
            title: track.title.clone(),
            format: track.format.clone(),
            source: track.source.as_str().to_owned(),
            // `format` stores normalized names for servable formats and the raw
            // codec otherwise.
            servable: matches!(track.format.as_str(), "srt" | "ass" | "vtt"),
            burnable: mariner_core::is_burnable_bitmap(
                track.source.as_str(),
                &track.format,
                track.track_index,
            ),
            forced: track.forced,
            is_default: track.is_default,
            hearing_impaired: track.hearing_impaired,
            track_index: track.track_index,
            created_at: track.created_at,
            updated_at: track.updated_at,
        }
    }
}

/// One provider subtitle search result.
#[derive(Debug, Serialize, ToSchema)]
pub struct SubtitleCandidateResponse {
    pub provider: String,
    pub provider_file_id: String,
    pub language: Option<String>,
    pub format: Option<String>,
    pub title: Option<String>,
    pub release_name: Option<String>,
    pub hearing_impaired: bool,
    pub forced: bool,
    pub downloads: Option<i64>,
    /// Frame rate the subtitle is timed for (e.g. 23.976), when known.
    pub fps: Option<f64>,
    /// Uploader/author, when known.
    pub uploader: Option<String>,
    /// The release year the provider matched, when known.
    pub year: Option<i64>,
}

impl SubtitleCandidateResponse {
    /// Build from a provider candidate.
    pub fn from_candidate(candidate: &mariner_core::SubtitleCandidate) -> Self {
        Self {
            provider: candidate.provider.clone(),
            provider_file_id: candidate.provider_file_id.clone(),
            language: candidate.language.clone(),
            format: candidate.format.clone(),
            title: candidate.title.clone(),
            release_name: candidate.release_name.clone(),
            hearing_impaired: candidate.hearing_impaired,
            forced: candidate.forced,
            downloads: candidate.downloads,
            fps: candidate.fps,
            uploader: candidate.uploader.clone(),
            year: candidate.year,
        }
    }
}

/// Request to download a provider subtitle candidate.
#[derive(Debug, serde::Deserialize, ToSchema)]
pub struct SubtitleDownloadRequest {
    pub provider: String,
    pub provider_file_id: String,
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub release_name: Option<String>,
    #[serde(default)]
    pub forced: bool,
    #[serde(default)]
    pub hearing_impaired: bool,
}

impl SubtitleDownloadRequest {
    /// Build a provider candidate from the request (provenance only — the
    /// server re-validates by downloading and sniffing the format).
    pub fn to_candidate(&self) -> mariner_core::SubtitleCandidate {
        mariner_core::SubtitleCandidate {
            provider: self.provider.clone(),
            provider_file_id: self.provider_file_id.clone(),
            language: self.language.clone(),
            format: None,
            title: self.title.clone(),
            release_name: self.release_name.clone(),
            hearing_impaired: self.hearing_impaired,
            forced: self.forced,
            downloads: None,
            fps: None,
            uploader: None,
            year: None,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum PlaybackSyncOutcome {
    Current,
    Applied,
    Conflict,
    Duplicate,
    BelowFloor,
}

/// The current authenticated viewer's authoritative playback snapshot.
#[derive(Debug, Serialize, ToSchema)]
pub struct PlaybackSyncResponse {
    /// Only returned by POST at playback launch. Echo on online saves for this launch.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(format = "uuid")]
    pub launch_id: Option<String>,
    /// Authenticated account, not profile. Bind writes with expected_viewer.
    #[schema(format = "uuid")]
    pub viewer_id: String,
    /// Protocol version. Clients must recognize this before attempting sync writes.
    pub version: i32,
    /// Send playback_sync=true on authenticated stream and HLS session GETs.
    pub transport_read_only: bool,
    /// Maximum distinct items per playback snapshots request.
    pub batch_limit: usize,
    /// Zero only if never recorded. Resets also advance this fence.
    pub revision: i64,
    /// Null for no state; a nonzero revision then denotes a reset. Legacy
    /// anchors with unknown or invalid duration use 0/0; invalid positions use
    /// zero with valid duration preserved. These are non-resumable, not resets.
    /// Never infer completion from position, even at the exact end.
    #[schema(required)]
    pub state: Option<PlaybackStateResponse>,
    pub outcome: PlaybackSyncOutcome,
}

impl PlaybackSyncResponse {
    pub fn from_sync(
        sync: &mariner_core::services::playback::PlaybackSync,
        viewer: &mariner_core::UserId,
    ) -> Self {
        use mariner_core::services::playback::SyncOutcome;
        Self {
            launch_id: None,
            version: 1,
            transport_read_only: true,
            viewer_id: viewer.to_string(),
            batch_limit: mariner_core::services::playback::BATCH_LIMIT,
            revision: sync.revision,
            state: sync
                .state
                .as_ref()
                .map(PlaybackStateResponse::from_sync_state),
            outcome: match sync.outcome {
                SyncOutcome::Current => PlaybackSyncOutcome::Current,
                SyncOutcome::Applied => PlaybackSyncOutcome::Applied,
                SyncOutcome::Conflict => PlaybackSyncOutcome::Conflict,
                SyncOutcome::Duplicate => PlaybackSyncOutcome::Duplicate,
                SyncOutcome::BelowFloor => PlaybackSyncOutcome::BelowFloor,
            },
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct PlaybackSnapshotItem {
    pub media_item_id: String,
    /// Null means unavailable, never evidence of deletion or completion.
    #[schema(required)]
    pub snapshot: Option<PlaybackSyncResponse>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct PlaybackSnapshotsResponse {
    pub version: i32,
    pub items: Vec<PlaybackSnapshotItem>,
}

impl PlaybackSnapshotsResponse {
    pub fn from_snapshots(
        rows: Vec<(
            mariner_core::ItemId,
            Option<mariner_core::services::playback::PlaybackSync>,
        )>,
        viewer: &mariner_core::UserId,
    ) -> Self {
        Self {
            version: 1,
            items: rows
                .into_iter()
                .map(|(id, sync)| PlaybackSnapshotItem {
                    media_item_id: id.to_string(),
                    snapshot: sync
                        .as_ref()
                        .map(|value| PlaybackSyncResponse::from_sync(value, viewer)),
                })
                .collect(),
        }
    }
}

/// A playback resume state as exposed over the API.
#[derive(Debug, Serialize, ToSchema)]
pub struct PlaybackStateResponse {
    pub media_item_id: String,
    pub position_seconds: f64,
    pub duration_seconds: f64,
    pub completed: bool,
    pub updated_at: i64,
}

impl PlaybackStateResponse {
    fn from_sync_state(state: &PlaybackState) -> Self {
        let mut dto = Self::from_state(state);
        let (position, duration) = sync_seconds(dto.position_seconds, dto.duration_seconds);
        dto.position_seconds = position;
        dto.duration_seconds = duration;
        dto
    }

    /// Build a `PlaybackStateResponse` from a domain playback state row.
    pub fn from_state(state: &PlaybackState) -> Self {
        PlaybackStateResponse {
            media_item_id: state.media_item_id.to_string(),
            position_seconds: state.position_seconds,
            duration_seconds: state.duration_seconds,
            completed: state.completed,
            updated_at: state.updated_at,
        }
    }
}

fn sync_seconds(position: f64, duration: f64) -> (f64, f64) {
    if !(duration > 0.0 && duration <= mariner_core::services::playback::ProgressSample::LIMIT) {
        return (0.0, 0.0);
    }
    if !(0.0..=duration).contains(&position) {
        return (0.0, duration);
    }
    (position, duration)
}

/// Trickplay manifest returned to the client.
///
/// Contains the sprite sheet URL, grid dimensions, and per-frame
/// timestamp→position mapping. The client uses this to render seek-bar
/// thumbnails.
#[derive(Debug, Serialize, ToSchema)]
pub struct TrickplayManifestResponse {
    /// URL to the sprite sheet JPEG, relative to the API root.
    pub sprite_url: String,
    /// Width of each thumbnail in the sprite grid.
    pub thumb_width: i64,
    /// Height of each thumbnail in the sprite grid.
    pub thumb_height: i64,
    /// Number of columns in the sprite grid.
    pub tile_columns: i64,
    /// Number of rows in the sprite grid.
    pub tile_rows: i64,
    /// Seconds between each sampled frame.
    pub interval_seconds: i64,
    /// Total number of thumbnail frames.
    pub frame_count: i64,
    /// Per-frame entries: `[{ "t": seconds, "x": px, "y": px },...]`.
    pub frames: serde_json::Value,
}

impl TrickplayManifestResponse {
    /// Build a `TrickplayManifestResponse` from a domain trickplay row.
    pub fn from_trickplay_data(
        item_id: mariner_core::ItemId,
        data: &mariner_core::TrickplayData,
    ) -> Self {
        let frames: serde_json::Value =
            serde_json::from_str(&data.manifest_json).unwrap_or_else(|e| {
                tracing::warn!(
                    item_id = %item_id,
                    error = %e,
                    "trickplay manifest JSON is corrupt — returning empty frame list"
                );
                serde_json::Value::Array(vec![])
            });

        Self {
            sprite_url: format!("/api/v1/items/{}/trickplay/sprite.jpg", item_id),
            thumb_width: data.thumb_width,
            thumb_height: data.thumb_height,
            tile_columns: data.tile_columns,
            tile_rows: data.tile_rows,
            interval_seconds: data.interval_seconds,
            frame_count: data.frame_count,
            frames,
        }
    }
}

/// One recent per-item trickplay generation failure (status endpoint).
#[derive(Debug, Serialize, ToSchema)]
pub struct TrickplayFailureResponse {
    /// The media item that failed generation.
    pub item_id: String,
    /// Source file path (the admin's investigation hook).
    pub path: String,
    /// The generation error.
    pub error: String,
}

/// One media marker (chapter / intro / credits segment).
#[derive(Debug, Serialize, ToSchema)]
pub struct MarkerDto {
    /// Marker row id.
    pub id: String,
    /// `chapter` | `intro` | `credits`.
    pub kind: String,
    /// Absolute start time in seconds.
    pub start_seconds: f64,
    /// Absolute end time in seconds — always present for intro/credits
    /// (the skip target); nullable for point-like chapters.
    pub end_seconds: Option<f64>,
    /// Embedded chapter title, when the file carries one; null otherwise
    /// (derived intro/credits rows and chapter rows without a title tag).
    pub title: Option<String>,
    /// `embedded` | `detection` | `manual` — the precedence order the player
    /// should use per kind (manual > detection > embedded).
    pub source: String,
    /// Confidence for interpreted/detected markers; null for manual and for
    /// plain chapters.
    pub confidence: Option<f64>,
}

impl MarkerDto {
    pub fn from_marker(m: &mariner_core::MediaMarker) -> Self {
        use mariner_core::{MarkerKind, MarkerSource};
        Self {
            id: m.id.to_string(),
            kind: match m.kind {
                MarkerKind::Chapter => "chapter",
                MarkerKind::Intro => "intro",
                MarkerKind::Credits => "credits",
            }
            .to_owned(),
            start_seconds: m.start_seconds,
            end_seconds: m.end_seconds,
            title: m.title.clone(),
            source: match m.source {
                MarkerSource::Embedded => "embedded",
                MarkerSource::Detection => "detection",
                MarkerSource::Manual => "manual",
            }
            .to_owned(),
            confidence: m.confidence,
        }
    }
}

/// All markers for one media item.
#[derive(Debug, Serialize, ToSchema)]
pub struct MarkersResponse {
    /// Markers in player precedence order per kind (manual > detection >
    /// embedded), then by start time.
    pub markers: Vec<MarkerDto>,
    /// The item's season analysis state — the read-side self-heal signal
    /// (D-10). The player polls while `absent`/`pending` (analysis was just
    /// enqueued by this very read, or is in flight) so a first-watch pill can
    /// appear mid-episode; `completed`/`failed` are terminal. Movies report
    /// `completed` (detection is TV-only, plan A.4).
    pub analysis_status: String,
}

impl MarkersResponse {
    pub fn from_markers(
        markers: &[mariner_core::MediaMarker],
        analysis_status: mariner_core::services::MarkerAnalysisState,
    ) -> Self {
        Self {
            markers: markers.iter().map(MarkerDto::from_marker).collect(),
            analysis_status: analysis_status.as_str().to_owned(),
        }
    }
}

/// Marker analysis worker pool status — the
/// trickplay-status contract: pool counters + the failed per-show/season rows.
#[derive(Debug, Serialize, ToSchema)]
pub struct MarkerStatusResponse {
    /// Seasons waiting in the queue.
    pub queue_depth: u64,
    /// Tasks completed since the pool started.
    pub total_processed: u64,
    /// Seasons successfully analyzed.
    pub completed: u64,
    /// Seasons whose analysis failed.
    pub failed: u64,
    /// Failed (show, season) rows — the D-7 "surfaced for investigation" list.
    pub failed_seasons: Vec<FailedMarkerAnalysisDto>,
}

impl MarkerStatusResponse {
    pub fn from_parts(
        status: &mariner_core::services::MarkerPoolStatus,
        failed_seasons: Vec<FailedMarkerAnalysisDto>,
    ) -> Self {
        Self {
            queue_depth: status.queue_depth,
            total_processed: status.total_processed,
            completed: status.completed,
            failed: status.failed,
            failed_seasons,
        }
    }
}

/// An interval for a manual marker — both ends required (D-4).
#[derive(Debug, Deserialize, ToSchema)]
pub struct MarkerTimesDto {
    pub start_seconds: f64,
    pub end_seconds: f64,
}

/// Trickplay worker pool status (API response).
#[derive(Debug, Serialize, ToSchema)]
pub struct TrickplayStatusResponse {
    /// Items waiting in the queue.
    pub queue_depth: u64,
    /// Tasks completed since the pool started.
    pub total_processed: u64,
    /// Items successfully generated.
    pub generated: u64,
    /// Items already fresh (skipped).
    pub already_fresh: u64,
    /// Items that failed generation.
    pub failed: u64,
    /// The most recent per-item generation failures (bounded, in-memory —
    /// which items keep failing and why; resets on restart).
    pub recent_failures: Vec<TrickplayFailureResponse>,
}

impl TrickplayStatusResponse {
    pub fn from_pool_status(s: &mariner_core::services::TrickplayPoolStatus) -> Self {
        Self {
            queue_depth: s.queue_depth,
            total_processed: s.total_processed,
            generated: s.generated,
            already_fresh: s.already_fresh,
            failed: s.failed,
            recent_failures: s
                .recent_failures
                .iter()
                .map(|f| TrickplayFailureResponse {
                    item_id: f.item_id.clone(),
                    path: f.path.clone(),
                    error: f.error.clone(),
                })
                .collect(),
        }
    }
}

/// The manual "generate trickplay now" pass result (admin action).
#[derive(Debug, Serialize, ToSchema)]
pub struct TrickplayGenerateResponse {
    /// Library the pass was scoped to; null = every library.
    pub library_id: Option<String>,
    /// Items currently missing a fresh sprite (the pass's target set — the
    /// DB is the queue). May exceed the capped batch size.
    pub total_pending: i64,
    /// Tasks accepted by the worker pool.
    pub enqueued: i64,
    /// Tasks dropped because the pool was saturated — run the pass again
    /// later.
    pub dropped: i64,
}

impl TrickplayGenerateResponse {
    /// Map a service pass report onto the wire format so handlers never
    /// hand-roll the struct literal.
    pub fn from_report(library_id: Option<String>, report: &TrickplayGenerateReport) -> Self {
        Self {
            library_id,
            total_pending: report.total_pending,
            enqueued: report.enqueued as i64,
            dropped: report.dropped as i64,
        }
    }
}

/// Numeric progress of a download preparation.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct DownloadProgressResponse {
    pub done: i64,
    pub total: Option<i64>,
    /// `us` | `bytes` | `items` | `percent`.
    pub unit: String,
    pub percent: Option<f64>,
    pub rate: Option<f64>,
}

fn progress_percent(done: i64, total: Option<i64>) -> Option<f64> {
    match total {
        Some(total) if total > 0 => Some((done as f64 / total as f64 * 100.0).clamp(0.0, 100.0)),
        _ => None,
    }
}

/// The storage sentinel for "never expires" → absent on the wire.
fn never_to_none(expires_at: i64) -> Option<i64> {
    (expires_at != i64::MAX).then_some(expires_at)
}

/// A download as exposed over the API: artifact + live preparation state.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct DownloadResponse {
    pub id: String,
    pub user_id: String,
    pub media_item_id: String,
    /// The media item's effective display title.
    pub title: String,
    /// The device that requested it (cosmetic snapshot).
    pub device_label: Option<String>,
    /// `queued` | `waiting` | `preparing` | `ready` | `failed` | `cancelled`.
    pub status: String,
    pub job_id: Option<String>,
    pub progress: Option<DownloadProgressResponse>,
    /// `playback_active` when the preparation is parked behind playback.
    pub waiting_reason: Option<String>,
    pub tier_name: String,
    pub container: String,
    pub video_codec: String,
    pub audio_codec: String,
    pub subtitle_track_id: Option<String>,
    /// Whether HDR/10-bit output was requested.
    pub hdr: bool,
    /// Dynamic range actually delivered (`sdr`, `sdr_tone_mapped`, `hdr10`, `hlg`, `sdr10`).
    pub delivered_mode: String,
    pub file_size: Option<i64>,
    /// Admission estimate (also the reservation while unfinished).
    pub estimated_bytes: i64,
    pub created_at: i64,
    pub ready_at: Option<i64>,
    /// `None` means the copy never expires (`downloads.ttl_seconds = 0`).
    /// Sending `i64::MAX` would overflow JS `Date` in the web client.
    pub expires_at: Option<i64>,
    /// The preparation's failure reason, when it failed.
    pub error: Option<String>,
}

impl DownloadResponse {
    /// Build from a domain view plus the item's resolved title.
    pub fn from_view(view: &mariner_core::services::DownloadWithJob, title: &str) -> Self {
        let job = view.job.as_ref();
        let download = &view.download;
        let status = mariner_core::services::status_of(download, job);
        let progress = job.and_then(|job| {
            job.progress_done.map(|done| DownloadProgressResponse {
                done,
                total: job.progress_total,
                unit: job
                    .progress_unit
                    .map(|unit| unit.as_str().to_owned())
                    .unwrap_or_else(|| "percent".to_owned()),
                percent: progress_percent(done, job.progress_total),
                rate: job.progress_rate,
            })
        });
        Self {
            id: download.id.to_string(),
            user_id: download.user_id.to_string(),
            media_item_id: download.media_item_id.to_string(),
            title: title.to_owned(),
            device_label: download.device_label.clone(),
            status: status.as_str().to_owned(),
            job_id: download.job_id.as_ref().map(ToString::to_string),
            progress,
            waiting_reason: job
                .and_then(|job| job.waiting_reason)
                .map(|reason| reason.as_str().to_owned()),
            tier_name: download.tier_name.clone(),
            container: download.container.clone(),
            video_codec: download.video_codec.clone(),
            audio_codec: download.audio_codec.clone(),
            subtitle_track_id: download.subtitle_track_id.as_ref().map(ToString::to_string),
            hdr: download.hdr,
            delivered_mode: download.delivered_mode.clone(),
            file_size: download.file_size,
            estimated_bytes: download.estimated_bytes,
            created_at: download.created_at,
            ready_at: download.ready_at,
            expires_at: never_to_none(download.expires_at),
            error: job.and_then(|job| job.error.clone()),
        }
    }
}

/// One selectable download quality tier.
#[derive(Debug, Serialize, ToSchema)]
pub struct DownloadTierResponse {
    /// Tier label, e.g. `"720p"` (or `"source"` for below-ladder content).
    pub name: String,
    pub width: i64,
    pub height: i64,
    pub video_bitrate_kbps: i64,
}

/// One encodable video codec.
#[derive(Debug, Serialize, ToSchema)]
pub struct DownloadCodecResponse {
    pub video_codec: String,
    pub container: String,
    pub label: String,
    /// True when this copy will be encoded on the GPU.
    pub hardware: bool,
}

/// The source file as offered by the download dialog.
#[derive(Debug, Serialize, ToSchema)]
pub struct DownloadOriginalResponse {
    pub filename: String,
    pub size_bytes: i64,
    pub content_type: String,
    pub container: Option<String>,
    pub video_codec: Option<String>,
    pub audio_codec: Option<String>,
    pub duration_seconds: Option<f64>,
}

/// The download options for an item: original file, quality ladder and codecs.
#[derive(Debug, Serialize, ToSchema)]
pub struct DownloadOptionsResponse {
    #[schema(required)]
    pub tiers: Vec<DownloadTierResponse>,
    pub original: Option<DownloadOriginalResponse>,
    #[schema(required)]
    pub codecs: Vec<DownloadCodecResponse>,
    /// Whether the server can encode an HDR/10-bit prepared copy.
    pub hdr_available: bool,
}

impl DownloadOptionsResponse {
    pub fn from_options(options: &mariner_core::services::DownloadOptions) -> Self {
        Self {
            tiers: options
                .tiers
                .iter()
                .map(DownloadTierResponse::from_tier)
                .collect(),
            original: options
                .original
                .as_ref()
                .map(|original| DownloadOriginalResponse {
                    filename: original.filename.clone(),
                    size_bytes: original.size_bytes,
                    content_type: original.content_type.to_owned(),
                    container: original.container.clone(),
                    video_codec: original.video_codec.clone(),
                    audio_codec: original.audio_codec.clone(),
                    duration_seconds: original.duration_seconds,
                }),
            codecs: options
                .codecs
                .iter()
                .map(|codec| DownloadCodecResponse {
                    video_codec: codec.video_codec.to_owned(),
                    container: codec.container.to_owned(),
                    label: codec.label.to_owned(),
                    hardware: codec.hardware,
                })
                .collect(),
            hdr_available: options.hdr_available,
        }
    }
}

impl DownloadTierResponse {
    pub fn from_tier(tier: &mariner_core::RenditionTier) -> Self {
        Self {
            name: tier.name.to_owned(),
            width: i64::from(tier.width),
            height: i64::from(tier.height),
            video_bitrate_kbps: i64::from(tier.video_bitrate_kbps),
        }
    }
}

/// Response body for a newly-created HLS session (the 200 body of
/// `GET /items/{id}/hls`).
#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct HlsSessionResponse {
    session_id: String,
    master_playlist_url: String,
    active_tiers: Vec<String>,
    /// Total item duration in seconds (probed) — the player uses this as the
    /// real seek-bar/timer total instead of the growing transcode window.
    duration_seconds: f64,
    /// Where in the source this session's transcode started (resume / far
    /// seek); 0 = from the beginning.
    start_seconds: f64,
    /// Dynamic range actually delivered (`sdr`, `sdr_tone_mapped`, `hdr10`, `hlg`, `sdr10`).
    delivered_mode: String,
}

impl HlsSessionResponse {
    /// Build the response for a session served under `base_path` — the
    /// authenticated route passes `/api/v1`, the guest route passes
    /// `/api/v1/share/{token}` so the playlist and its relative segments
    /// resolve through the token-scoped serve route.
    pub(crate) fn from_info(
        info: &HlsSessionInfo,
        duration_seconds: f64,
        start_seconds: f64,
        base_path: &str,
    ) -> Self {
        Self {
            session_id: info.session_id.clone(),
            master_playlist_url: format!("{base_path}/hls/{}/master.m3u8", info.session_id),
            active_tiers: info.tiers.iter().map(|t| t.name.to_string()).collect(),
            duration_seconds,
            start_seconds,
            delivered_mode: info.delivered_mode.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn sync_anchors_never_synthesize_a_seek_to_the_end() {
        for duration in [0.0, -1.0, 31_536_001.0, f64::INFINITY, f64::NAN] {
            assert_eq!(sync_seconds(20.0, duration), (0.0, 0.0));
        }
        for position in [-1.0, 150.0, f64::INFINITY, f64::NAN] {
            assert_eq!(sync_seconds(position, 100.0), (0.0, 100.0));
        }
        assert_eq!(sync_seconds(100.0, 100.0), (100.0, 100.0));
    }

    fn info() -> HlsSessionInfo {
        HlsSessionInfo {
            session_id: "11111111-2222-4333-8444-555555555555".to_owned(),
            session_dir: PathBuf::from("/tmp/hls/session"),
            master_playlist_path: PathBuf::from("/tmp/hls/session/master.m3u8"),
            tiers: Vec::new(),
            delivered_mode: "sdr".to_owned(),
        }
    }

    #[test]
    fn hls_response_uses_the_caller_base_path() {
        let auth = HlsSessionResponse::from_info(&info(), 10.0, 0.0, "/api/v1");
        assert_eq!(
            auth.master_playlist_url,
            "/api/v1/hls/11111111-2222-4333-8444-555555555555/master.m3u8"
        );

        let guest = HlsSessionResponse::from_info(&info(), 10.0, 0.0, "/api/v1/share/tok-1");
        assert_eq!(
            guest.master_playlist_url,
            "/api/v1/share/tok-1/hls/11111111-2222-4333-8444-555555555555/master.m3u8"
        );
    }

    #[test]
    fn subtitle_response_keeps_servable_and_marks_embedded_bitmap_burnable() {
        use mariner_core::{ItemId, SubtitleId, SubtitleSource};
        let base = Subtitle {
            id: SubtitleId::new(),
            media_item_id: ItemId::new(),
            language: Some("eng".to_owned()),
            title: None,
            format: "hdmv_pgs_subtitle".to_owned(),
            source: SubtitleSource::Embedded,
            forced: false,
            is_default: false,
            hearing_impaired: false,
            track_index: Some(2),
            file_path: None,
            converted_path: None,
            provider: None,
            provider_file_id: None,
            created_at: 0,
            updated_at: 0,
        };
        let pgs = SubtitleResponse::from_subtitle(&base);
        assert!(!pgs.servable, "bitmap tracks stay not servable as WebVTT");
        assert!(pgs.burnable, "embedded PGS is burnable");

        let dvd = SubtitleResponse::from_subtitle(&Subtitle {
            format: "dvd_subtitle".to_owned(),
            ..base.clone()
        });
        assert!(dvd.burnable);

        let sidecar_bitmap = SubtitleResponse::from_subtitle(&Subtitle {
            source: SubtitleSource::External,
            ..base.clone()
        });
        assert!(!sidecar_bitmap.burnable, "only embedded bitmap tracks burn");

        let text = SubtitleResponse::from_subtitle(&Subtitle {
            format: "srt".to_owned(),
            ..base
        });
        assert!(text.servable);
        assert!(!text.burnable);
    }

    #[test]
    fn technical_info_hides_the_probe_error_from_non_admins() {
        let detail = TechnicalInfoDetail {
            summary: None,
            audio_tracks: Vec::new(),
            subtitle_tracks: Vec::new(),
            probe: mariner_core::services::ProbeStatusView {
                status: mariner_core::services::ProbeStatus::Failed,
                error: Some("/movies/x.mkv: invalid data".to_owned()),
                attempts: 2,
            },
        };

        let admin = TechnicalInfoResponse::from_detail(&detail, true);
        assert_eq!(admin.probe_state, ProbeStateResponse::Failed);
        assert_eq!(admin.probe_attempts, 2);
        assert!(admin.probe_error.is_some());

        let viewer = TechnicalInfoResponse::from_detail(&detail, false);
        assert_eq!(viewer.probe_state, ProbeStateResponse::Failed);
        assert!(viewer.probe_error.is_none());
    }
}
