//! Download model: a durable prepared copy of one media item.
//!
//! The row owns the artifact and the rendition that produced it; execution
//! state (status, progress, error, cancellation) lives on its `jobs` row.

use crate::{DeviceId, DownloadId, ItemId, JobId, JobStatus, SubtitleId, UserId, WaitingReason};

#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
pub struct Download {
    pub id: DownloadId,
    pub user_id: UserId,
    pub media_item_id: ItemId,
    /// The queue job that prepares this copy; `NULL` only if a crash landed
    /// between insert and enqueue, which the maintenance pass reclaims.
    pub job_id: Option<JobId>,

    /// Provenance only, never a gate.
    pub device_id: Option<DeviceId>,
    pub device_label: Option<String>,
    pub requested_session_id: Option<String>,

    pub tier_name: String,
    /// The resolved ladder rung, snapshotted at enqueue time.
    pub width: i64,
    pub height: i64,
    pub video_bitrate_kbps: i64,
    pub container: String,
    pub video_codec: String,
    pub audio_codec: String,
    /// Burned-in subtitle track, if any (provenance, no FK).
    pub subtitle_track_id: Option<SubtitleId>,
    /// Whether HDR/10-bit output was explicitly requested.
    pub hdr: bool,
    /// Dynamic range actually delivered (`sdr`, `sdr_tone_mapped`, `hdr10`, `hlg`, `sdr10`).
    pub delivered_mode: String,
    /// Stable hash over the rendition fields — the reuse/dedupe key.
    pub rendition_hash: String,

    pub file_path: Option<String>,
    pub file_size: Option<i64>,
    /// Admission estimate (duration × bitrate), also the reservation amount.
    pub estimated_bytes: i64,

    pub created_at: i64,
    /// `NULL` while queued/preparing/failed.
    pub ready_at: Option<i64>,
    /// Retention deadline: creation + TTL until ready, then `ready_at` + TTL.
    pub expires_at: i64,
}

impl Download {
    /// Whether the artifact is complete and servable.
    pub fn is_ready(&self) -> bool {
        self.ready_at.is_some() && self.file_path.is_some()
    }
}

#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
pub struct DownloadWithUser {
    pub id: DownloadId,
    pub user_id: UserId,
    pub media_item_id: ItemId,
    pub job_id: Option<JobId>,
    pub device_id: Option<DeviceId>,
    pub device_label: Option<String>,
    pub requested_session_id: Option<String>,
    pub tier_name: String,
    pub width: i64,
    pub height: i64,
    pub video_bitrate_kbps: i64,
    pub container: String,
    pub video_codec: String,
    pub audio_codec: String,
    pub subtitle_track_id: Option<SubtitleId>,
    pub hdr: bool,
    pub delivered_mode: String,
    pub rendition_hash: String,
    pub file_path: Option<String>,
    pub file_size: Option<i64>,
    pub estimated_bytes: i64,
    pub created_at: i64,
    pub ready_at: Option<i64>,
    pub expires_at: i64,
    pub username: String,
    /// The linked job's status (absent for an unlinked or pruned job).
    pub job_status: Option<JobStatus>,
    /// Why a queued job is parked (`playback_active`).
    pub job_waiting_reason: Option<WaitingReason>,
}

/// `file_path`/`file_size`/`ready_at` start empty.
#[derive(Debug, Clone)]
pub struct NewDownload {
    pub id: DownloadId,
    pub user_id: UserId,
    pub media_item_id: ItemId,
    pub job_id: Option<JobId>,
    pub device_id: Option<DeviceId>,
    pub device_label: Option<String>,
    pub requested_session_id: Option<String>,
    pub tier_name: String,
    pub width: i64,
    pub height: i64,
    pub video_bitrate_kbps: i64,
    pub container: String,
    pub video_codec: String,
    pub audio_codec: String,
    pub subtitle_track_id: Option<SubtitleId>,
    pub hdr: bool,
    pub delivered_mode: String,
    pub rendition_hash: String,
    pub estimated_bytes: i64,
    pub created_at: i64,
    pub expires_at: i64,
}
