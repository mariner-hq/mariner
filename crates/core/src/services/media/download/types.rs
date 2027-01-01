use super::*;
use crate::{SubtitleId, UserId, WaitingReason};
use mariner_db::models::download::Download;
use mariner_db::models::error::ModelError;
use mariner_db::models::job::Job as JobRow;
use mariner_media::hls::RenditionTier;
use std::path::PathBuf;
use thiserror::Error;

/// The queue kind that prepares a copy.
pub(crate) const JOB_KIND: &str = "download_transcode";

/// Admission and encode limits for prepared copies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DownloadLimits {
    /// In-flight copies (the queue's per-kind concurrency).
    pub max_concurrent: usize,
    /// ffmpeg thread cap for one copy; `0` = auto (`min(4, cores/2)`).
    pub threads: u32,
    /// Per-user cap over ready + reserved bytes; `0` = unlimited.
    pub max_bytes_per_user: u64,
    /// Never let a copy consume the last bytes of the cache volume.
    pub min_free_bytes: u64,
    /// Global cache budget; `0` = unlimited.
    pub max_cache_bytes: u64,
    /// Copies one account may have queued/preparing; `0` = unlimited.
    pub max_in_flight_per_user: usize,
}

impl Default for DownloadLimits {
    fn default() -> Self {
        Self {
            max_concurrent: 1,
            threads: 0,
            max_bytes_per_user: 50 * 1024 * 1024 * 1024,
            min_free_bytes: 2 * 1024 * 1024 * 1024,
            max_cache_bytes: 100 * 1024 * 1024 * 1024,
            max_in_flight_per_user: 4,
        }
    }
}

#[derive(Debug, Clone)]
pub struct DownloadActor {
    pub user_id: UserId,
    pub is_admin: bool,
    pub device_id: Option<crate::DeviceId>,
    /// Opaque session id — provenance only, never a gate.
    pub session_id: Option<String>,
}

#[derive(Error, Debug)]
#[non_exhaustive]
pub enum DownloadServiceError {
    #[error("item not found: {0}")]
    ItemNotFound(String),

    #[error("file missing: {0}")]
    FileMissing(String),

    #[error("download not found: {0}")]
    DownloadNotFound(String),

    #[error("download expired: {0}")]
    DownloadExpired(String),

    #[error("download quality is not available: {0}")]
    InvalidTier(String),

    #[error("this server cannot encode: {0}")]
    InvalidCodec(String),

    #[error("item must be probed before a copy can be prepared: {0}")]
    NotProbed(String),

    #[error("download is still being prepared: {0}")]
    NotReady(String),

    #[error("not enough disk space: {0}")]
    StorageFull(String),

    #[error("download quota exceeded: {0}")]
    UserQuotaExceeded(String),

    #[error("the download queue is full")]
    QueueFull,

    #[error("too many downloads are already in flight for this account")]
    TooManyActiveDownloads,

    #[error("subtitle track not found: {0}")]
    SubtitleTrackNotFound(String),

    #[error("subtitle track cannot be burned: {0}")]
    SubtitleUnsupported(String),

    #[error("tone mapping is unavailable: {0}")]
    TonemapUnavailable(String),

    #[error("transcode failed: {0}")]
    TranscodeFailed(String),

    #[error("ffmpeg not found")]
    TranscoderNotFound,

    #[error("io error: {0}")]
    IoError(String),

    #[error("database error: {0}")]
    DatabaseError(String),

    #[error("internal error: {0}")]
    Internal(String),
}

impl From<ModelError> for DownloadServiceError {
    fn from(e: ModelError) -> Self {
        match e {
            ModelError::MediaItemNotFound(id) => Self::ItemNotFound(id),
            ModelError::DownloadNotFound(id) => Self::DownloadNotFound(id),
            other => Self::DatabaseError(other.to_string()),
        }
    }
}

impl From<crate::services::QueueError> for DownloadServiceError {
    fn from(e: crate::services::QueueError) -> Self {
        match e {
            crate::services::QueueError::Full => Self::QueueFull,
            crate::services::QueueError::Database(message) => Self::DatabaseError(message),
            other => Self::Internal(other.to_string()),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct DownloadRequest {
    /// Quality tier name from the item's source-aware ladder; `None` = 720p.
    pub tier: Option<String>,
    /// Video codec from the options endpoint; `None` = H.264.
    pub video_codec: Option<String>,
    pub subtitle_track_id: Option<SubtitleId>,
    /// Explicit HDR/10-bit request (default false = SDR tone-mapped).
    pub hdr: bool,
}

/// The job is absent for a reused ready artifact whose job was already pruned.
#[derive(Debug, Clone)]
pub struct DownloadWithJob {
    pub download: Download,
    pub job: Option<JobRow>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DownloadStatus {
    Queued,
    Waiting,
    Preparing,
    Ready,
    Failed,
    Cancelled,
}

impl DownloadStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Waiting => "waiting",
            Self::Preparing => "preparing",
            Self::Ready => "ready",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }
}

/// Takes the three fields rather than a full `JobRow` so the admin list (which
/// joins only status/reason) and the service cannot drift. A ready artifact
/// always wins over a job verdict.
pub fn status_from_parts(
    ready: bool,
    job_status: Option<crate::JobStatus>,
    waiting_reason: Option<WaitingReason>,
) -> DownloadStatus {
    if ready {
        return DownloadStatus::Ready;
    }
    match job_status {
        Some(crate::JobStatus::Queued) => {
            if waiting_reason == Some(WaitingReason::PlaybackActive) {
                DownloadStatus::Waiting
            } else {
                DownloadStatus::Queued
            }
        }
        Some(crate::JobStatus::Running) => DownloadStatus::Preparing,
        Some(crate::JobStatus::Failed) => DownloadStatus::Failed,
        Some(crate::JobStatus::Cancelled) => DownloadStatus::Cancelled,
        _ => DownloadStatus::Queued,
    }
}

pub fn status_of(download: &Download, job: Option<&JobRow>) -> DownloadStatus {
    status_from_parts(
        download.ready_at.is_some(),
        job.map(|job| job.status),
        job.and_then(|job| job.waiting_reason),
    )
}

#[derive(Debug, Clone)]
pub struct ServedOriginal {
    pub file_path: PathBuf,
    pub filename: String,
    pub file_size: i64,
    pub content_type: &'static str,
}

#[derive(Debug, Clone)]
pub struct ServedDownload {
    pub file_path: PathBuf,
    pub file_size: i64,
    pub filename: String,
    pub content_type: &'static str,
}

#[derive(Debug, Clone)]
pub struct OriginalInfo {
    pub filename: String,
    pub size_bytes: i64,
    pub content_type: &'static str,
    pub container: Option<String>,
    pub video_codec: Option<String>,
    pub audio_codec: Option<String>,
    pub duration_seconds: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct DownloadOptions {
    pub tiers: Vec<RenditionTier>,
    pub original: Option<OriginalInfo>,
    pub codecs: Vec<DownloadCodec>,
    /// Whether this server can encode an HDR/10-bit prepared copy.
    pub hdr_available: bool,
}
