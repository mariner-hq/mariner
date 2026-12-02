//! Offline downloads: prepared copies on the on-demand queue.
//!
//! Two serving paths:
//! - **Original passthrough** — the source file itself, immediate, no job.
//! - **Prepared copy** — a queued transcode at a chosen rendition, progress and
//!   cancellation on the `jobs` row, served once ready.
//!
//! This module owns the artifact, rendition and admission policy; execution
//! state lives on the job. `job.rs` is the `download_transcode` handler.

mod encoder;
mod job;
mod rendition;
mod retention;

#[cfg(test)]
mod tests;

pub use encoder::DownloadEncoders;
pub use rendition::{DownloadCodec, DownloadRendition};
/// The download temp-file shape (`{id}.part.{ext}`), shared with the startup
/// reconciliation sweep so both places agree on what this service owns.
pub(crate) use retention::is_partial_name;

use crate::events::{DownloadProgress, DownloadUpdated, EventBus};
use crate::parental::ContentRestriction;
use crate::services::access;
use crate::services::parental::assert_item_viewable;
use crate::services::{QueueService, SubtitleService, SubtitleServiceError};
use crate::{DownloadId, ItemId, JobId, SubtitleId, UserId, WaitingReason};
use mariner_db::models::download::{self, Download, DownloadWithUser, NewDownload};
use mariner_db::models::error::ModelError;
use mariner_db::models::job as job_store;
use mariner_db::models::job::Job as JobRow;
use mariner_db::models::media_item;
use mariner_db::models::media_metadata;
use mariner_db::models::technical_info;
use mariner_db::write_actor::WriteActorHandle;
use mariner_media::hls::RenditionTier;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use thiserror::Error;
use tokio::sync::OnceCell;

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
    /// Maximum copies one account may have queued/preparing at once;
    /// `0` = unlimited.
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

/// The authenticated caller asking for a download.
#[derive(Debug, Clone)]
pub struct DownloadActor {
    pub user_id: UserId,
    pub is_admin: bool,
    pub device_id: Option<crate::DeviceId>,
    /// Opaque session id — provenance only, never a gate.
    pub session_id: Option<String>,
}

/// Errors from the download service.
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

/// The caller-supplied shape of a prepared-copy request.
#[derive(Debug, Clone, Default)]
pub struct DownloadRequest {
    /// Quality tier name from the item's source-aware ladder; `None` = 720p.
    pub tier: Option<String>,
    /// Video codec from the options endpoint; `None` = H.264.
    pub video_codec: Option<String>,
    /// A subtitle track to burn in; `None` = none.
    pub subtitle_track_id: Option<SubtitleId>,
}

/// A download plus its execution state (absent for a reused ready artifact
/// whose job was already pruned).
#[derive(Debug, Clone)]
pub struct DownloadWithJob {
    pub download: Download,
    pub job: Option<JobRow>,
}

/// User-facing download state, derived from the artifact and its job.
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

/// Derive the API/UI state from the artifact and the job's execution fields.
///
/// Takes the three fields rather than a full `JobRow` so the admin list
/// (which joins only status/reason) and the service cannot drift on the
/// mapping. A ready artifact always wins over a job verdict.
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

/// Derive the API/UI state from the artifact and its job.
pub fn status_of(download: &Download, job: Option<&JobRow>) -> DownloadStatus {
    status_from_parts(
        download.ready_at.is_some(),
        job.map(|job| job.status),
        job.and_then(|job| job.waiting_reason),
    )
}

/// The original file, ready to attach to a response.
#[derive(Debug, Clone)]
pub struct ServedOriginal {
    pub file_path: PathBuf,
    pub filename: String,
    pub file_size: i64,
    pub content_type: &'static str,
}

/// Metadata for serving a prepared copy.
#[derive(Debug, Clone)]
pub struct ServedDownload {
    pub file_path: PathBuf,
    pub file_size: i64,
    pub filename: String,
    pub content_type: &'static str,
}

/// The source file as offered in the download dialog.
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

/// Everything the dialog needs in one call.
#[derive(Debug, Clone)]
pub struct DownloadOptions {
    pub tiers: Vec<RenditionTier>,
    pub original: Option<OriginalInfo>,
    pub codecs: Vec<DownloadCodec>,
}

/// Offline downloads: admission, enqueue, serving, retention.
#[derive(Clone)]
pub struct DownloadService {
    pub(super) pool: sqlx::SqlitePool,
    pub(super) write_actor: Option<WriteActorHandle>,
    pub(super) cache_dir: PathBuf,
    pub(super) ttl_seconds: u64,
    pub(super) limits: DownloadLimits,
    pub(super) config_store: Option<Arc<crate::config_store::ConfigStore>>,
    pub(super) subtitle_service: Option<SubtitleService>,
    /// Shared so a clone captured by the job registry sees the queue attached
    /// later in boot (the queue needs the registry to exist first).
    pub(super) queue: Arc<std::sync::OnceLock<QueueService>>,
    pub(super) codecs: Arc<OnceCell<Vec<DownloadCodec>>>,
    /// Hardware encoders resolved at boot (empty = software only).
    pub(super) encoders: Arc<DownloadEncoders>,
    /// Serializes request admission. Downloads are user-initiated, so one lock
    /// is cheaper than a keyed map and makes check → insert → enqueue → link
    /// atomic: two clients can never create two rows for one deduped job.
    pub(super) request_lock: Arc<tokio::sync::Mutex<()>>,
    /// Owner-scoped live hints (`download.updated`). Absent in unit tests and
    /// tooling that build the service without a bus; publishing is always
    /// best-effort and never gates the request/prepare path.
    pub(super) events: Option<EventBus>,
}

impl DownloadService {
    pub fn new(pool: sqlx::SqlitePool, cache_dir: PathBuf, ttl_seconds: u64) -> Self {
        Self {
            pool,
            write_actor: None,
            cache_dir,
            ttl_seconds,
            limits: DownloadLimits::default(),
            config_store: None,
            subtitle_service: None,
            queue: Arc::new(std::sync::OnceLock::new()),
            codecs: Arc::new(OnceCell::new()),
            encoders: Arc::new(DownloadEncoders::default()),
            request_lock: Arc::new(tokio::sync::Mutex::new(())),
            events: None,
        }
    }

    /// Attach the event bus — enables owner-scoped `download.updated` hints.
    pub fn with_events(mut self, events: EventBus) -> Self {
        self.events = Some(events);
        self
    }

    /// Attach admission/encode limits (`[downloads]` config).
    pub fn with_limits(mut self, limits: DownloadLimits) -> Self {
        self.limits = limits;
        self
    }

    /// Attach the subtitle service — enables burning a track into the copy.
    pub fn with_subtitle_service(mut self, service: SubtitleService) -> Self {
        self.subtitle_service = Some(service);
        self
    }

    /// Attach the runtime config store — enables the hot TTL override.
    pub fn with_config_store(mut self, store: Arc<crate::config_store::ConfigStore>) -> Self {
        self.config_store = Some(store);
        self
    }

    /// Attach the hardware encoders resolved at boot (`[hardware] encoding`).
    pub fn with_encoders(mut self, encoders: DownloadEncoders) -> Self {
        self.encoders = Arc::new(encoders);
        self
    }

    /// Attach the on-demand queue — required to enqueue prepared copies.
    ///
    /// The slot is shared by every clone, so a service captured before the
    /// queue exists (the job registry) becomes queue-aware when boot attaches
    /// it. Setting twice is a no-op: there is exactly one queue per process.
    pub fn with_queue(self, queue: QueueService) -> Self {
        let _ = self.queue.set(queue);
        self
    }

    /// Attach the write actor. Called after construction in the binary crate.
    pub fn with_write_actor(mut self, handle: WriteActorHandle) -> Self {
        self.write_actor = Some(handle);
        self
    }

    pub fn limits(&self) -> DownloadLimits {
        self.limits
    }

    // ------------------------------------------------------------------
    // Live hints (owner-scoped SSE)
    // ------------------------------------------------------------------

    /// Publish one owner-scoped hint. The audience is the row's owner, so a
    /// download never reaches another account. Publishing is best-effort: a
    /// missing bus is a no-op and subscriber failures are contained by the bus
    /// (they must never make a download depend on realtime delivery).
    pub(super) async fn announce(&self, event: DownloadUpdated) {
        if let Some(events) = &self.events {
            events.publish(&event).await;
        }
    }

    /// Re-publish a view's current derived state.
    ///
    /// Used by the API after a caller-driven transition (cancel/retry) and
    /// after admission; it always reflects the row + job, so the event can
    /// never disagree with the next REST snapshot.
    pub async fn announce_view(&self, view: &DownloadWithJob) {
        self.announce(Self::event_for(view)).await;
    }

    /// Build the event for a loaded row + job.
    pub(super) fn event_for(view: &DownloadWithJob) -> DownloadUpdated {
        let DownloadWithJob { download, job } = view;
        let status = status_of(download, job.as_ref());
        DownloadUpdated {
            owner: download.user_id.clone(),
            download_id: download.id.clone(),
            status: status.as_str().to_owned(),
            progress: job.as_ref().and_then(|job| {
                job.progress_done.map(|done| {
                    DownloadProgress::new(
                        done,
                        job.progress_total,
                        job.progress_unit
                            .map(|unit| unit.as_str())
                            .unwrap_or("percent"),
                        job.progress_rate,
                    )
                })
            }),
            waiting_reason: job
                .as_ref()
                .and_then(|job| job.waiting_reason)
                .map(|reason| reason.as_str().to_owned()),
            file_size: download.file_size,
            error: job.as_ref().and_then(|job| job.error.clone()),
        }
    }

    /// Publish a transition the row/job rows cannot express on their own
    /// (e.g. `preparing` before the first persisted tick, or `ready` with the
    /// final artifact size).
    pub(super) async fn announce_state(
        &self,
        owner: &UserId,
        download_id: &DownloadId,
        status: DownloadStatus,
        progress: Option<DownloadProgress>,
        file_size: Option<i64>,
        error: Option<String>,
    ) {
        self.announce(DownloadUpdated {
            owner: owner.clone(),
            download_id: download_id.clone(),
            status: status.as_str().to_owned(),
            progress,
            waiting_reason: None,
            file_size,
            error,
        })
        .await;
    }

    /// Publish the terminal hint for a row that no longer exists (deleted,
    /// expired, evicted or found unavailable). The vocabulary has no
    /// `removed` status, so `cancelled` marks "the row is gone"; the client
    /// refetches the list to confirm.
    pub(super) async fn announce_removed(&self, row: &Download) {
        self.announce_state(
            &row.user_id,
            &row.id,
            DownloadStatus::Cancelled,
            None,
            None,
            None,
        )
        .await;
    }

    fn wa(&self) -> Result<&WriteActorHandle, DownloadServiceError> {
        self.write_actor.as_ref().ok_or_else(|| {
            DownloadServiceError::Internal("write_actor not set — call with_write_actor()".into())
        })
    }

    fn now() -> i64 {
        crate::util::now_secs().unwrap_or(0)
    }

    /// The effective TTL: the hot DB override when present, else the
    /// construction-time value.
    fn current_ttl(&self) -> u64 {
        if let Some(store) = &self.config_store
            && let Some(def) = crate::config::find_setting_def("downloads.ttl_seconds")
            && let Some(ttl) = store.get(def).as_u64()
        {
            return ttl;
        }
        self.ttl_seconds
    }

    /// The retention deadline for a row created now.
    ///
    /// `downloads.ttl_seconds = 0` is documented as "never clean up", so it
    /// maps to `i64::MAX` rather than "expire this instant" — every expiry
    /// check (`get_owned`, the retention sweep, admission sums) just compares
    /// against `now`.
    pub(super) fn expires_at(&self, now: i64) -> i64 {
        match self.current_ttl() {
            0 => i64::MAX,
            ttl => now.saturating_add(i64::try_from(ttl).unwrap_or(i64::MAX)),
        }
    }

    /// Effective titles for the given media item ids (one batched lookup).
    pub async fn titles_for_item_ids(
        &self,
        item_ids: &[ItemId],
    ) -> Result<std::collections::HashMap<ItemId, String>, crate::services::ServiceError> {
        let metadata = media_metadata::find_by_media_item_ids(&self.pool, item_ids).await?;
        Ok(metadata
            .into_iter()
            .map(|m| (m.media_item_id, m.title))
            .collect())
    }

    // ------------------------------------------------------------------
    // Prepared copies
    // ------------------------------------------------------------------

    /// Enqueue a prepared copy (or return a reusable/in-flight one).
    pub async fn request_download(
        &self,
        actor: &DownloadActor,
        item_id: ItemId,
        restriction: Option<&ContentRestriction>,
        request: DownloadRequest,
    ) -> Result<DownloadWithJob, DownloadServiceError> {
        // Admission is rare (a person clicking download), so a single lock is
        // the cheapest correct way to make the whole sequence atomic.
        let _guard = self.request_lock.lock().await;

        let item = self
            .authorize_present_item(
                &item_id,
                restriction,
                Some((&actor.user_id, actor.is_admin)),
            )
            .await?;
        let rendition = self.build_rendition(&item, &request).await?;
        let now = Self::now();
        let hash = rendition.hash();

        // Reuse a live ready artifact for the same rendition.
        if let Some(existing) =
            download::find_ready_for_rendition(&self.pool, &actor.user_id, &item_id, &hash, now)
                .await?
        {
            if self.artifact_is_present(&existing).await {
                return self.with_job(existing).await;
            }
            // The database said ready but the file is gone: reclaim the row so
            // the caller gets a fresh preparation instead of a 404 on Save.
            self.purge(&existing).await;
        }

        let dedupe_key = format!(
            "download:{}:{}:{}",
            actor.user_id.as_str(),
            item_id.as_str(),
            hash
        );
        if let Some(existing_job) =
            job_store::find_active_by_dedupe_key(&self.pool, &dedupe_key).await?
        {
            return self.download_for_job(existing_job).await;
        }

        // Per-user in-flight cap: dedupe already reuses an active copy above,
        // so this only rejects genuinely new concurrent work. Without it one
        // account can occupy every queue slot with tier/codec permutations.
        // 0 = unlimited.
        let max_in_flight = i64::try_from(self.limits.max_in_flight_per_user).unwrap_or(i64::MAX);
        if max_in_flight > 0
            && download::count_in_flight_for_user(&self.pool, &actor.user_id).await?
                >= max_in_flight
        {
            return Err(DownloadServiceError::TooManyActiveDownloads);
        }

        let estimated_bytes = self.admit(&actor.user_id, &item, &rendition, now).await?;
        let expires_at = self.expires_at(now);
        let download_id = DownloadId::new();
        let device_label = self.device_label(actor.device_id.as_ref()).await;
        let new = NewDownload {
            id: download_id.clone(),
            user_id: actor.user_id.clone(),
            media_item_id: item_id.clone(),
            job_id: None,
            device_id: actor.device_id.clone(),
            device_label,
            requested_session_id: actor.session_id.clone(),
            tier_name: rendition.tier.name.to_owned(),
            width: i64::from(rendition.tier.width),
            height: i64::from(rendition.tier.height),
            video_bitrate_kbps: i64::from(rendition.tier.video_bitrate_kbps),
            container: rendition.container.to_owned(),
            video_codec: rendition.video_codec.to_owned(),
            audio_codec: rendition.audio_codec.to_owned(),
            subtitle_track_id: rendition.subtitle_track_id.clone(),
            rendition_hash: hash,
            estimated_bytes,
            created_at: now,
            expires_at,
        };

        let queue = self.queue.get().ok_or_else(|| {
            DownloadServiceError::Internal("the download queue is not configured".to_owned())
        })?;
        let mut created = download::insert(self.wa()?, &new).await?;

        let enqueue = queue
            .enqueue(
                crate::services::EnqueueRequest::new(JOB_KIND)
                    .subject(Some(item_id.to_string()))
                    .config(serde_json::json!({ "download_id": download_id.to_string() }))
                    .dedupe_key(Some(dedupe_key))
                    .owner(Some(actor.user_id.clone())),
            )
            .await;

        let job = match enqueue {
            Ok(outcome) if outcome.is_created() => outcome.job().clone(),
            Ok(outcome) => {
                // The dedupe key coalesced with a job that already exists (only
                // reachable if another process wrote it). Our freshly inserted
                // row can never become ready — the job payload names the
                // winning row — so drop ours and return the real one.
                let _ = download::delete_by_id(self.wa()?, download_id.clone()).await;
                return self.download_for_job(outcome.job().clone()).await;
            }
            Err(error) => {
                // Never leave an orphan preparation row behind.
                let _ = download::delete_by_id(self.wa()?, download_id.clone()).await;
                return Err(error.into());
            }
        };
        if let Err(error) = download::set_job_id(self.wa()?, &download_id, &job.id).await {
            // Without the link this row looks like a crash orphan and would be
            // swept while the job is still running.
            let _ = queue.cancel(&job.id, None, true).await;
            let _ = download::delete_by_id(self.wa()?, download_id.clone()).await;
            return Err(DownloadServiceError::DatabaseError(error.to_string()));
        }
        created.job_id = Some(job.id.clone());

        // Re-read the job so an admission that landed while the kind was
        // parked reports `waiting`; the queue sets that reason inside the same
        // enqueue, and the returned value predates it.
        let job = job_store::find_by_id(&self.pool, &job.id)
            .await?
            .unwrap_or(job);
        let view = DownloadWithJob {
            download: created,
            job: Some(job),
        };
        // Announce outside the admission lock: a slow subscriber must never
        // extend the window in which another request waits.
        drop(_guard);
        self.announce_view(&view).await;
        Ok(view)
    }

    /// The caller's downloads (retained), newest first.
    pub async fn list_for_user(
        &self,
        user_id: UserId,
        restriction: Option<&ContentRestriction>,
        is_admin: bool,
    ) -> Result<Vec<DownloadWithJob>, DownloadServiceError> {
        let rows = download::find_active_by_user(&self.pool, user_id.clone(), Self::now()).await?;
        let visible = self
            .filter_viewable(rows, &user_id, is_admin, restriction)
            .await?;
        self.attach_jobs(visible).await
    }

    /// Every download with its owner — the admin view.
    pub async fn list_all_admin(&self) -> Result<Vec<DownloadWithUser>, DownloadServiceError> {
        Ok(download::list_all(&self.pool).await?)
    }

    /// Load one owned download (the route's authorization gate). `is_admin`
    /// bypasses ownership; item grant/ceiling are always re-applied.
    pub async fn get_owned(
        &self,
        user_id: UserId,
        download_id: DownloadId,
        restriction: Option<&ContentRestriction>,
        is_admin: bool,
    ) -> Result<DownloadWithJob, DownloadServiceError> {
        let not_found = || DownloadServiceError::DownloadNotFound(download_id.to_string());
        let row = download::find_by_id(&self.pool, download_id.clone()).await?;
        if !is_admin && row.user_id != user_id {
            return Err(not_found());
        }
        if !self
            .item_access_allowed(&row.media_item_id, &user_id, is_admin, restriction)
            .await?
        {
            return Err(not_found());
        }
        let now = Self::now();
        if row.expires_at <= now {
            self.cancel_job(row.job_id.as_ref()).await;
            self.purge(&row).await;
            return Err(DownloadServiceError::DownloadExpired(
                download_id.to_string(),
            ));
        }
        self.with_job(row).await
    }

    /// Metadata for serving a ready artifact.
    pub async fn get_download(
        &self,
        user_id: UserId,
        download_id: DownloadId,
        restriction: Option<&ContentRestriction>,
        is_admin: bool,
    ) -> Result<ServedDownload, DownloadServiceError> {
        let DownloadWithJob { download, .. } = self
            .get_owned(user_id, download_id.clone(), restriction, is_admin)
            .await?;
        let (Some(path), Some(size)) = (&download.file_path, download.file_size) else {
            return Err(DownloadServiceError::NotReady(download_id.to_string()));
        };
        let path = PathBuf::from(path);
        if !tokio::fs::try_exists(&path).await.unwrap_or(false) {
            self.purge(&download).await;
            return Err(DownloadServiceError::DownloadExpired(
                download_id.to_string(),
            ));
        }
        let item = media_item::find_by_id(&self.pool, download.media_item_id.clone())
            .await
            .map_err(|_| DownloadServiceError::DownloadNotFound(download_id.to_string()))?;
        let stem = Path::new(&item.path)
            .file_stem()
            .and_then(|stem| stem.to_str())
            .map(sanitize_filename)
            .unwrap_or_else(|| format!("download_{download_id}"));
        Ok(ServedDownload {
            file_path: path,
            file_size: size,
            filename: format!("{stem}.{}", download.container),
            content_type: container_content_type(&download.container),
        })
    }

    /// Delete one owned download (artifact + row).
    pub async fn delete_download(
        &self,
        user_id: UserId,
        download_id: DownloadId,
    ) -> Result<bool, DownloadServiceError> {
        let row = download::find_by_id(&self.pool, download_id.clone()).await?;
        if row.user_id != user_id {
            return Err(DownloadServiceError::DownloadNotFound(
                download_id.to_string(),
            ));
        }
        self.delete_inner(row).await
    }

    /// Delete any download (admin).
    pub async fn delete_download_admin(
        &self,
        download_id: DownloadId,
    ) -> Result<bool, DownloadServiceError> {
        let row = download::find_by_id(&self.pool, download_id.clone()).await?;
        self.delete_inner(row).await
    }

    async fn delete_inner(&self, row: Download) -> Result<bool, DownloadServiceError> {
        if let Some(path) = &row.file_path
            && tokio::fs::try_exists(path).await.unwrap_or(false)
        {
            tokio::fs::remove_file(path)
                .await
                .map_err(|e| DownloadServiceError::IoError(e.to_string()))?;
        }
        let deleted = download::delete_by_id(self.wa()?, row.id.clone()).await?;
        if deleted {
            self.announce_removed(&row).await;
        }
        Ok(deleted)
    }

    // ------------------------------------------------------------------
    // Original passthrough
    // ------------------------------------------------------------------

    /// The source file for a direct, no-transcode save. Authorization is the
    /// same as every item read; playability is deliberately ignored.
    pub async fn original_file(
        &self,
        actor: &DownloadActor,
        item_id: ItemId,
        restriction: Option<&ContentRestriction>,
    ) -> Result<ServedOriginal, DownloadServiceError> {
        let item = self
            .authorize_present_item(
                &item_id,
                restriction,
                Some((&actor.user_id, actor.is_admin)),
            )
            .await?;
        let path = PathBuf::from(&item.path);
        let metadata = tokio::fs::metadata(&path)
            .await
            .map_err(|_| DownloadServiceError::FileMissing(item.path.clone()))?;
        if !metadata.is_file() {
            return Err(DownloadServiceError::FileMissing(item.path.clone()));
        }
        let filename = path
            .file_name()
            .and_then(|name| name.to_str())
            .map(str::to_owned)
            .unwrap_or_else(|| format!("download.{}", item.id));
        let tech = technical_info::find_optional_by_media_item_id(&self.pool, item_id)
            .await
            .map_err(|e| DownloadServiceError::DatabaseError(e.to_string()))?;
        let content_type = tech
            .as_ref()
            .and_then(|info| info.container.as_deref())
            .map(container_content_type)
            .unwrap_or_else(|| extension_content_type(&path));
        Ok(ServedOriginal {
            file_path: path,
            filename,
            file_size: i64::try_from(metadata.len()).unwrap_or(i64::MAX),
            content_type,
        })
    }

    // ------------------------------------------------------------------
    // Options + maintenance
    // ------------------------------------------------------------------

    /// Tiers, original-file metadata and encode-capable codecs.
    pub async fn options(
        &self,
        item_id: ItemId,
        restriction: Option<&ContentRestriction>,
        viewer: Option<(&UserId, bool)>,
    ) -> Result<DownloadOptions, DownloadServiceError> {
        let item = self
            .authorize_present_item(&item_id, restriction, viewer)
            .await?;
        let tiers = self.resolve_tiers(&item).await?;
        let tech = technical_info::find_optional_by_media_item_id(&self.pool, item_id)
            .await
            .map_err(|e| DownloadServiceError::DatabaseError(e.to_string()))?;
        let path = PathBuf::from(&item.path);
        let size = tokio::fs::metadata(&path)
            .await
            .map(|metadata| i64::try_from(metadata.len()).unwrap_or(i64::MAX))
            .unwrap_or(item.size);
        let original = Some(OriginalInfo {
            filename: path
                .file_name()
                .and_then(|name| name.to_str())
                .map(str::to_owned)
                .unwrap_or_else(|| "download".to_owned()),
            size_bytes: size,
            content_type: tech
                .as_ref()
                .and_then(|info| info.container.as_deref())
                .map(container_content_type)
                .unwrap_or_else(|| extension_content_type(&path)),
            container: tech.as_ref().and_then(|info| info.container.clone()),
            video_codec: tech.as_ref().and_then(|info| info.video_codec.clone()),
            audio_codec: tech.as_ref().and_then(|info| info.audio_codec.clone()),
            duration_seconds: tech.as_ref().and_then(|info| info.duration_seconds),
        });
        Ok(DownloadOptions {
            tiers,
            original,
            codecs: self.codecs().await,
        })
    }

    // ------------------------------------------------------------------
    // Internals
    // ------------------------------------------------------------------

    /// The row a queue job prepares (the job payload's `download_id`).
    async fn download_for_job(&self, job: JobRow) -> Result<DownloadWithJob, DownloadServiceError> {
        let download = download::find_by_job_id(&self.pool, &job.id)
            .await?
            .ok_or_else(|| {
                DownloadServiceError::Internal(
                    "an active download job has no artifact row".to_owned(),
                )
            })?;
        Ok(DownloadWithJob {
            download,
            job: Some(job),
        })
    }

    async fn artifact_is_present(&self, download: &Download) -> bool {
        match &download.file_path {
            Some(path) => tokio::fs::try_exists(path).await.unwrap_or(false),
            None => false,
        }
    }

    async fn with_job(&self, download: Download) -> Result<DownloadWithJob, DownloadServiceError> {
        let job = match &download.job_id {
            Some(id) => job_store::find_by_id(&self.pool, id).await?,
            None => None,
        };
        Ok(DownloadWithJob { download, job })
    }

    async fn attach_jobs(
        &self,
        rows: Vec<Download>,
    ) -> Result<Vec<DownloadWithJob>, DownloadServiceError> {
        let ids: Vec<JobId> = rows.iter().filter_map(|row| row.job_id.clone()).collect();
        let jobs = job_store::find_by_ids(&self.pool, &ids).await?;
        let by_id: std::collections::HashMap<JobId, JobRow> =
            jobs.into_iter().map(|job| (job.id.clone(), job)).collect();
        Ok(rows
            .into_iter()
            .map(|download| DownloadWithJob {
                job: download
                    .job_id
                    .as_ref()
                    .and_then(|id| by_id.get(id).cloned()),
                download,
            })
            .collect())
    }

    async fn filter_viewable(
        &self,
        rows: Vec<Download>,
        user_id: &UserId,
        is_admin: bool,
        restriction: Option<&ContentRestriction>,
    ) -> Result<Vec<Download>, DownloadServiceError> {
        if rows.is_empty() {
            return Ok(rows);
        }
        let item_ids: Vec<ItemId> = rows.iter().map(|row| row.media_item_id.clone()).collect();
        let library_by_item: std::collections::HashMap<ItemId, crate::LibraryId> =
            media_item::find_by_ids(&self.pool, &item_ids)
                .await
                .map_err(DownloadServiceError::from)?
                .into_iter()
                .map(|item| (item.id.clone(), item.library_id))
                .collect();
        let granted = if is_admin {
            None
        } else {
            Some(
                access::granted_library_ids(&self.pool, user_id)
                    .await
                    .map_err(|e| DownloadServiceError::DatabaseError(e.to_string()))?,
            )
        };
        // One query for every rating instead of one per row: this list is
        // polled every 2–5 s while a download is active.
        let ratings = if restriction.is_some() {
            Some(
                media_item::find_restriction_ratings_bulk(&self.pool, &item_ids)
                    .await
                    .map_err(DownloadServiceError::from)?,
            )
        } else {
            None
        };
        let mut visible = Vec::with_capacity(rows.len());
        for row in rows {
            let Some(library_id) = library_by_item.get(&row.media_item_id) else {
                continue;
            };
            if let (Some(restriction), Some(ratings)) = (restriction, ratings.as_ref()) {
                let allowed = ratings.get(&row.media_item_id).is_none_or(|ratings| {
                    restriction.allows(ratings.item_rating.as_deref())
                        && restriction.allows(ratings.show_rating.as_deref())
                });
                if !allowed {
                    continue;
                }
            }
            if let Some(granted) = &granted
                && !granted.contains(library_id)
            {
                continue;
            }
            visible.push(row);
        }
        Ok(visible)
    }

    async fn item_access_allowed(
        &self,
        item_id: &ItemId,
        user_id: &UserId,
        is_admin: bool,
        restriction: Option<&ContentRestriction>,
    ) -> Result<bool, DownloadServiceError> {
        match self
            .authorize_item(item_id, restriction, Some((user_id, is_admin)))
            .await
        {
            Ok(_) => Ok(true),
            Err(DownloadServiceError::ItemNotFound(_)) => Ok(false),
            Err(e) => Err(e),
        }
    }

    async fn authorize_item(
        &self,
        item_id: &ItemId,
        restriction: Option<&ContentRestriction>,
        viewer: Option<(&UserId, bool)>,
    ) -> Result<media_item::MediaItem, DownloadServiceError> {
        assert_item_viewable(&self.pool, restriction, item_id.clone())
            .await
            .map_err(|_| DownloadServiceError::ItemNotFound(item_id.to_string()))?;
        let item = media_item::find_by_id(&self.pool, item_id.clone())
            .await
            .map_err(DownloadServiceError::from)?;
        if let Some((user_id, is_admin)) = viewer
            && !access::can_access_library(&self.pool, is_admin, user_id, &item.library_id)
                .await
                .map_err(|e| DownloadServiceError::DatabaseError(e.to_string()))?
        {
            return Err(DownloadServiceError::ItemNotFound(item_id.to_string()));
        }
        Ok(item)
    }

    async fn authorize_present_item(
        &self,
        item_id: &ItemId,
        restriction: Option<&ContentRestriction>,
        viewer: Option<(&UserId, bool)>,
    ) -> Result<media_item::MediaItem, DownloadServiceError> {
        let item = self.authorize_item(item_id, restriction, viewer).await?;
        if item.missing_since.is_some() {
            return Err(DownloadServiceError::FileMissing(item_id.to_string()));
        }
        Ok(item)
    }

    /// Resolve the cosmetic device label once, at request time.
    async fn device_label(&self, device_id: Option<&crate::DeviceId>) -> Option<String> {
        let device_id = device_id?;
        mariner_db::models::device::find_by_id(&self.pool, device_id)
            .await
            .ok()
            .flatten()
            .and_then(|device| device.label.or(device.name))
    }

    async fn purge(&self, row: &Download) {
        if let Some(path) = &row.file_path {
            let _ = tokio::fs::remove_file(path).await;
        }
        if let Some(wa) = self.write_actor.as_ref()
            && download::delete_by_id(wa, row.id.clone())
                .await
                .unwrap_or(false)
        {
            // Retention, expiry, eviction or a vanished artifact: tell the
            // owner the row is gone instead of waiting for the poll backstop.
            self.announce_removed(row).await;
        }
    }

    /// Map the subtitle service's error classes onto download errors.
    pub(super) async fn materialize_burn(
        &self,
        item_id: ItemId,
        track_id: SubtitleId,
    ) -> Result<PathBuf, DownloadServiceError> {
        let service = self.subtitle_service.as_ref().ok_or_else(|| {
            DownloadServiceError::Internal("subtitle burn-in is not configured".to_owned())
        })?;
        service
            .materialize_for_burn(item_id, track_id)
            .await
            .map_err(|e| match e {
                SubtitleServiceError::TrackNotFound(id) => {
                    DownloadServiceError::SubtitleTrackNotFound(id)
                }
                SubtitleServiceError::UnsupportedFormat(format) => {
                    DownloadServiceError::SubtitleUnsupported(format)
                }
                SubtitleServiceError::FileMissing(id) => DownloadServiceError::FileMissing(id),
                other => DownloadServiceError::Internal(other.to_string()),
            })
    }
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn sanitize_filename(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_' || c == ' ' {
                c
            } else {
                '_'
            }
        })
        .collect::<String>()
        .trim()
        .replace("  ", " ")
}

/// MIME type from ffprobe's comma-joined container aliases.
fn container_content_type(container: &str) -> &'static str {
    for token in container
        .split(',')
        .map(|token| token.trim().to_ascii_lowercase())
    {
        match token.as_str() {
            "mp4" | "mov" | "m4v" => return "video/mp4",
            "matroska" | "mkv" => return "video/x-matroska",
            "webm" => return "video/webm",
            "avi" => return "video/x-msvideo",
            "mpegts" | "ts" => return "video/mp2t",
            "flv" => return "video/x-flv",
            "ogg" => return "video/ogg",
            "mp3" => return "audio/mpeg",
            "flac" => return "audio/flac",
            _ => {}
        }
    }
    "application/octet-stream"
}

/// MIME type from the file extension when no probe data exists.
fn extension_content_type(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("mp4") | Some("m4v") | Some("mov") => "video/mp4",
        Some("mkv") => "video/x-matroska",
        Some("webm") => "video/webm",
        Some("avi") => "video/x-msvideo",
        Some("ts") => "video/mp2t",
        Some("mp3") => "audio/mpeg",
        Some("flac") => "audio/flac",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod helper_tests {
    use super::*;

    #[test]
    fn container_mime_prefers_the_first_known_alias() {
        assert_eq!(container_content_type("matroska,webm"), "video/x-matroska");
        assert_eq!(container_content_type("mov,mp4,m4a"), "video/mp4");
        assert_eq!(container_content_type("nope"), "application/octet-stream");
    }

    #[test]
    fn extension_mime_is_a_fallback() {
        assert_eq!(
            extension_content_type(Path::new("/a/movie.mkv")),
            "video/x-matroska"
        );
        assert_eq!(
            extension_content_type(Path::new("/a/movie.mp4")),
            "video/mp4"
        );
    }

    #[test]
    fn sanitize_strips_separators() {
        assert_eq!(sanitize_filename("a/b:c*d"), "a_b_c_d");
    }
}
