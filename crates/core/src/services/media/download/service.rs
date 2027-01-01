use super::*;
use crate::events::EventBus;
use crate::parental::ContentRestriction;
use crate::services::access;
use crate::services::parental::assert_item_viewable;
use crate::services::{QueueService, SubtitleBurnIn, SubtitleService, SubtitleServiceError};
use crate::{DownloadId, ItemId, SubtitleId, UserId};
use mariner_db::models::download::{self, Download};
use mariner_db::models::job as job_store;
use mariner_db::models::job::Job as JobRow;
use mariner_db::models::media_item;
use mariner_db::models::technical_info;
use mariner_db::write_actor::WriteActorHandle;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::OnceCell;

#[derive(Clone)]
pub struct DownloadService {
    pub(super) transfers: Arc<transfer::Transfers>,
    pub(super) pool: sqlx::SqlitePool,
    pub(super) write_actor: Option<WriteActorHandle>,
    pub(super) cache_dir: PathBuf,
    pub(super) ttl_seconds: u64,
    pub(super) limits: DownloadLimits,
    pub(super) config_store: Option<Arc<crate::config_store::ConfigStore>>,
    pub(super) subtitle_service: Option<SubtitleService>,
    /// Shared so the executor captured by the job registry sees the queue
    /// attached later in boot.
    pub(super) queue: Arc<std::sync::OnceLock<QueueService>>,
    pub(super) codecs: Arc<OnceCell<Vec<DownloadCodec>>>,
    /// Hardware encoders resolved at boot (empty = software only).
    pub(super) encoders: Arc<DownloadEncoders>,
    /// Serializes request admission so check → insert → enqueue → link is atomic
    /// and two clients can never create two rows for one deduped job. Downloads
    /// are user-initiated, so one lock beats a keyed map.
    pub(super) request_lock: Arc<tokio::sync::Mutex<()>>,
    /// Owner-scoped `download.updated` hints; absent in tests and tooling, and
    /// publishing never gates the request/prepare path.
    pub(super) events: Option<EventBus>,
    /// Config `streaming.tonemap_enabled`.
    pub(super) tonemap_enabled: bool,
    /// Whether the CPU zscale/tonemap filters probed available at startup.
    pub(super) tonemap_filters_available: bool,
}

impl DownloadService {
    pub fn new(pool: sqlx::SqlitePool, cache_dir: PathBuf, ttl_seconds: u64) -> Self {
        Self {
            transfers: Arc::default(),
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
            tonemap_enabled: true,
            tonemap_filters_available: true,
        }
    }

    /// Configure tone-mapping from `streaming.tonemap_enabled` and the filter probe.
    pub fn with_tonemap(mut self, enabled: bool, filters_available: bool) -> Self {
        self.tonemap_enabled = enabled;
        self.tonemap_filters_available = filters_available;
        self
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

    /// Required to enqueue prepared copies. The slot is shared by every clone, so
    /// a service captured before the queue exists becomes queue-aware once boot
    /// attaches it; setting twice is a no-op.
    pub fn with_queue(self, queue: QueueService) -> Self {
        let _ = self.queue.set(queue);
        self
    }

    pub fn with_write_actor(mut self, handle: WriteActorHandle) -> Self {
        self.write_actor = Some(handle);
        self
    }

    pub fn limits(&self) -> DownloadLimits {
        self.limits
    }

    pub(super) fn wa(&self) -> Result<&WriteActorHandle, DownloadServiceError> {
        self.write_actor.as_ref().ok_or_else(|| {
            DownloadServiceError::Internal("write_actor not set — call with_write_actor()".into())
        })
    }

    pub(super) fn now() -> i64 {
        crate::util::now_secs().unwrap_or(0)
    }

    /// The hot DB override when present, else the construction-time value.
    fn current_ttl(&self) -> u64 {
        if let Some(store) = &self.config_store
            && let Some(def) = crate::config::find_setting_def("downloads.ttl_seconds")
            && let Some(ttl) = store.get(def).as_u64()
        {
            return ttl;
        }
        self.ttl_seconds
    }

    /// `downloads.ttl_seconds = 0` means "never clean up", so it maps to
    /// `i64::MAX` rather than expiring at once — every expiry check simply
    /// compares against `now`.
    pub(super) fn expires_at(&self, now: i64) -> i64 {
        match self.current_ttl() {
            0 => i64::MAX,
            ttl => now.saturating_add(i64::try_from(ttl).unwrap_or(i64::MAX)),
        }
    }

    /// The route's authorization gate: `is_admin` bypasses ownership, but item
    /// grant and rating ceiling are always re-applied.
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

    // Original passthrough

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

    // Options + maintenance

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
        let codecs = self.codecs().await;
        let mut hdr_available = false;
        if self.tonemap_enabled {
            for codec in &codecs {
                if self.codec_can_encode_10bit(codec.video_codec).await {
                    hdr_available = true;
                    break;
                }
            }
        }
        Ok(DownloadOptions {
            tiers,
            original,
            codecs,
            hdr_available,
        })
    }

    // Internals

    /// The row a queue job prepares (the job payload's `download_id`).
    pub(super) async fn download_for_job(
        &self,
        job: JobRow,
    ) -> Result<DownloadWithJob, DownloadServiceError> {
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

    pub(super) async fn artifact_is_present(&self, download: &Download) -> bool {
        match &download.file_path {
            Some(path) => tokio::fs::try_exists(path).await.unwrap_or(false),
            None => false,
        }
    }

    pub(super) async fn with_job(
        &self,
        download: Download,
    ) -> Result<DownloadWithJob, DownloadServiceError> {
        let job = match &download.job_id {
            Some(id) => job_store::find_by_id(&self.pool, id).await?,
            None => None,
        };
        Ok(DownloadWithJob { download, job })
    }

    pub(super) async fn item_access_allowed(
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

    pub(super) async fn authorize_item(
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

    pub(super) async fn authorize_present_item(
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
    /// Resolve a requested burn-in track (text file or embedded bitmap stream),
    /// mapping the subtitle service's error classes onto download errors.
    pub(super) async fn resolve_burn_in(
        &self,
        item_id: ItemId,
        track_id: SubtitleId,
    ) -> Result<mariner_media::transcode::DownloadBurnIn, DownloadServiceError> {
        let service = self.subtitle_service.as_ref().ok_or_else(|| {
            DownloadServiceError::Internal("subtitle burn-in is not configured".to_owned())
        })?;
        let resolved =
            match service
                .resolve_burn_in(item_id, track_id)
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
                })? {
                SubtitleBurnIn::Text(path) => mariner_media::transcode::DownloadBurnIn::Text(path),
                SubtitleBurnIn::EmbeddedBitmap { stream_index } => {
                    mariner_media::transcode::DownloadBurnIn::EmbeddedBitmap { stream_index }
                }
            };
        Ok(resolved)
    }
}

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
