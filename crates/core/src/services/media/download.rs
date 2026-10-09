use crate::config::find_setting_def;
use crate::config_store::ConfigStore;
use crate::services::access;
use crate::services::parental::assert_item_viewable;
use crate::services::{ServiceError, SubtitleService};
use crate::{DownloadId, ItemId, SubtitleId, UserId};
use mariner_db::models::download::{self, Download, DownloadWithUser, NewDownload};
use mariner_db::models::error::ModelError;
use mariner_db::models::media_item;
use mariner_db::models::media_metadata;
use mariner_db::models::technical_info;
use mariner_db::write_actor::WriteActorHandle;
use mariner_media::hls::{resolve_tiers, RenditionTier, RENDITION_LADDER};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use thiserror::Error;
use tokio::sync::Semaphore;

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

/// Maximum concurrent download transcode jobs.
const MAX_CONCURRENT_DOWNLOAD_JOBS: usize = 2;

// ---------------------------------------------------------------------------
// Public types
// ---------------------------------------------------------------------------

/// Errors from the download service layer.
#[derive(Error, Debug)]
pub enum DownloadServiceError {
    #[error("item not found: {0}")]
    ItemNotFound(String),

    #[error("file missing: {0}")]
    FileMissing(String),

    #[error("download not found: {0}")]
    DownloadNotFound(String),

    #[error("download expired")]
    DownloadExpired(String),

    /// The requested quality tier is not available for this source.
    #[error("download quality is not available: {0}")]
    InvalidTier(String),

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

// ---------------------------------------------------------------------------
// DownloadService
// ---------------------------------------------------------------------------

#[derive(Clone)]
pub struct DownloadService {
    pool: sqlx::SqlitePool,
    write_actor: Option<WriteActorHandle>,
    cache_dir: PathBuf,
    ttl_seconds: u64,
    semaphore: Arc<Semaphore>,
    /// Runtime config store — when present, the hot `downloads.ttl_seconds`
    /// override is read at every request.
    config_store: Option<Arc<ConfigStore>>,
    /// Subtitle service — resolves a selected track to a burn-in file. `None`
    /// disables the subtitle-burn option (downloads still work without it).
    subtitle_service: Option<SubtitleService>,
}

impl DownloadService {
    pub fn new(pool: sqlx::SqlitePool, cache_dir: PathBuf, ttl_seconds: u64) -> Self {
        Self {
            pool,
            write_actor: None,
            cache_dir,
            ttl_seconds,
            semaphore: Arc::new(Semaphore::new(MAX_CONCURRENT_DOWNLOAD_JOBS)),
            config_store: None,
            subtitle_service: None,
        }
    }

    /// Attach the subtitle service — enables burning a selected track into the
    /// offline rendition.
    pub fn with_subtitle_service(mut self, service: SubtitleService) -> Self {
        self.subtitle_service = Some(service);
        self
    }

    /// Attach the runtime config store — enables the hot TTL override.
    /// Called from the binary crate.
    pub fn with_config_store(mut self, store: Arc<ConfigStore>) -> Self {
        self.config_store = Some(store);
        self
    }

    /// The effective TTL at this moment: the hot DB override when present,
    /// otherwise the construction-time value.
    fn current_ttl(&self) -> u64 {
        if let Some(store) = &self.config_store {
            if let Some(def) = find_setting_def("downloads.ttl_seconds") {
                if let Some(ttl) = store.get(def).as_u64() {
                    return ttl;
                }
            }
        }
        self.ttl_seconds
    }

    /// Attach the write actor. Called after construction in the binary crate.
    pub fn with_write_actor(mut self, handle: WriteActorHandle) -> Self {
        self.write_actor = Some(handle);
        self
    }

    /// Effective display titles for the given media item ids — one batched
    /// metadata lookup (used by the admin download list). Items without a
    /// metadata row are absent from the map.
    pub async fn titles_for_item_ids(
        &self,
        item_ids: &[ItemId],
    ) -> Result<std::collections::HashMap<ItemId, String>, ServiceError> {
        let metadata = media_metadata::find_by_media_item_ids(&self.pool, item_ids).await?;
        Ok(metadata
            .into_iter()
            .map(|m| (m.media_item_id, m.title))
            .collect())
    }

    /// The write actor handle, required for any write path.
    fn wa(&self) -> Result<&WriteActorHandle, DownloadServiceError> {
        self.write_actor.as_ref().ok_or_else(|| {
            DownloadServiceError::Internal("write_actor not set — call with_write_actor()".into())
        })
    }

    /// Request a download for a media item — transcode, cache, and track.
    /// `is_admin` gates the grant check: an ungranted standard user
    /// gets the same 404 as a missing item.
    ///
    /// `tier` selects a rung of the shared HLS ladder (defaults to 720p when
    /// omitted or unknown for the source); `subtitle_track_id` burns an
    /// available track into the video (never fetched from a provider here —
    /// the user picks from the item's existing tracks).
    pub async fn request_download(
        &self,
        user_id: UserId,
        is_admin: bool,
        item_id: ItemId,
        device_id: &str,
        tier: Option<&str>,
        subtitle_track_id: Option<&SubtitleId>,
    ) -> Result<Download, DownloadServiceError> {
        let item = media_item::find_by_id(&self.pool, item_id.clone())
            .await
            .map_err(DownloadServiceError::from)?;

        if !is_admin {
            let allowed = access::can_access_library(&self.pool, false, &user_id, &item.library_id)
                .await
                .map_err(|e| DownloadServiceError::DatabaseError(e.to_string()))?;
            if !allowed {
                return Err(DownloadServiceError::ItemNotFound(item_id.to_string()));
            }
        }

        assert_item_viewable(&self.pool, None, item_id.clone())
            .await
            .map_err(|_| DownloadServiceError::ItemNotFound(item_id.to_string()))?;

        if item.missing_since.is_some() {
            return Err(DownloadServiceError::FileMissing(format!(
                "item {} is missing from disk",
                item_id
            )));
        }

        let source_path = PathBuf::from(&item.path);
        if !source_path.exists() {
            return Err(DownloadServiceError::FileMissing(format!(
                "source file does not exist: {}",
                item.path
            )));
        }

        let selected_tier = self.select_tier(&item_id, tier).await?;
        let burn_path = match subtitle_track_id {
            Some(track_id) => Some(
                self.subtitle_service
                    .as_ref()
                    .ok_or_else(|| {
                        DownloadServiceError::Internal(
                            "subtitle burn-in is not configured".to_owned(),
                        )
                    })?
                    .materialize_for_burn(item_id.clone(), track_id.clone())
                    .await
                    .map_err(|e| DownloadServiceError::Internal(e.to_string()))?,
            ),
            None => None,
        };

        tokio::fs::create_dir_all(&self.cache_dir)
            .await
            .map_err(|e| DownloadServiceError::IoError(e.to_string()))?;

        let now = now_secs();
        let expires_at = now + self.current_ttl() as i64;
        let download_id = DownloadId::new();
        let output_path = self.cache_dir.join(format!("{}.mp4", download_id));

        let file_size = self
            .transcode_to_file(
                &source_path,
                &output_path,
                &selected_tier,
                burn_path.as_deref(),
            )
            .await?;

        let new_download = NewDownload {
            user_id,
            media_item_id: item_id,
            device_id: device_id.to_owned(),
            file_path: output_path.to_string_lossy().to_string(),
            file_size,
            tier_name: Some(selected_tier.name.to_owned()),
            subtitle_track_id: subtitle_track_id.map(|id| id.to_string()),
            created_at: now,
            expires_at,
        };

        match download::insert(self.wa()?, download_id, &new_download).await {
            Ok(download) => Ok(download),
            Err(e) => {
                // Clean up the cached file — no DB row references it
                // and the background cleanup task won't find it.
                let _ = tokio::fs::remove_file(&output_path).await;
                Err(e.into())
            }
        }
    }

    /// Return metadata for serving a cached download by its ID.
    ///
    /// Verifies that `user_id` owns this download record — returns
    /// `DownloadNotFound` on mismatch (same 404 surface as a genuinely
    /// missing row, so caller cannot enumerate downloads by ID).
    pub async fn get_download(
        &self,
        user_id: UserId,
        download_id: DownloadId,
    ) -> Result<ServedDownload, DownloadServiceError> {
        let download = download::find_by_id(&self.pool, download_id.clone())
            .await
            .map_err(DownloadServiceError::from)?;

        if download.user_id != user_id {
            return Err(DownloadServiceError::DownloadNotFound(
                download_id.to_string(),
            ));
        }

        let now = now_secs();
        if download.expires_at <= now {
            let path = Path::new(&download.file_path);
            if path.exists() {
                let _ = tokio::fs::remove_file(path).await;
            }
            let _ = download::delete_by_id(self.wa()?, download_id.clone()).await;
            return Err(DownloadServiceError::DownloadExpired(
                download_id.to_string(),
            ));
        }

        let path = PathBuf::from(&download.file_path);
        if !path.exists() {
            let _ = download::delete_by_id(self.wa()?, download_id.clone()).await;
            return Err(DownloadServiceError::DownloadExpired(
                download_id.to_string(),
            ));
        }

        let item = media_item::find_by_id(&self.pool, download.media_item_id.clone())
            .await
            .map_err(|_| DownloadServiceError::ItemNotFound(download.media_item_id.to_string()))?;

        let filename = Path::new(&item.path)
            .file_stem()
            .and_then(|s| s.to_str())
            .map(|s| format!("{}.mp4", sanitize_filename(s)))
            .unwrap_or_else(|| format!("download_{}.mp4", download_id));

        Ok(ServedDownload {
            file_path: path,
            file_size: download.file_size,
            filename,
        })
    }

    /// Delete a download record and its cached file.
    ///
    /// Verifies that `user_id` owns this download record before deleting.
    pub async fn delete_download(
        &self,
        user_id: UserId,
        download_id: DownloadId,
    ) -> Result<bool, DownloadServiceError> {
        let download = download::find_by_id(&self.pool, download_id.clone())
            .await
            .map_err(DownloadServiceError::from)?;

        if download.user_id != user_id {
            return Err(DownloadServiceError::DownloadNotFound(
                download_id.to_string(),
            ));
        }

        self.delete_download_inner(download_id).await
    }

    /// Delete any download record and its cached file, regardless of owner —
    /// the admin path. Shares the fs+DB teardown with the user path.
    pub async fn delete_download_admin(
        &self,
        download_id: DownloadId,
    ) -> Result<bool, DownloadServiceError> {
        self.delete_download_inner(download_id).await
    }

    /// List every download (expired included) with its owning user's name —
    /// the admin downloads view.
    pub async fn list_all_admin(&self) -> Result<Vec<DownloadWithUser>, DownloadServiceError> {
        download::list_all(&self.pool)
            .await
            .map_err(DownloadServiceError::from)
    }

    /// Shared teardown: remove the cached file (if any) then the DB row.
    /// Returns true when a row was deleted; `DownloadNotFound` when the
    /// record does not exist.
    async fn delete_download_inner(
        &self,
        download_id: DownloadId,
    ) -> Result<bool, DownloadServiceError> {
        let download = download::find_by_id(&self.pool, download_id.clone())
            .await
            .map_err(DownloadServiceError::from)?;

        let path = PathBuf::from(&download.file_path);
        // Async stat — a blocking `Path::exists` would stall an async
        // worker per request; `try_exists` is the same syscall
        // without the runtime stall.
        if tokio::fs::try_exists(&path).await.unwrap_or(false) {
            tokio::fs::remove_file(&path)
                .await
                .map_err(|e| DownloadServiceError::IoError(e.to_string()))?;
        }

        download::delete_by_id(self.wa()?, download_id)
            .await
            .map_err(DownloadServiceError::from)
    }

    /// List active downloads for a user, optionally filtered by device.
    pub async fn list_active(
        &self,
        user_id: UserId,
        device_id: Option<&str>,
    ) -> Result<Vec<Download>, DownloadServiceError> {
        let now = now_secs();
        if let Some(device_id) = device_id {
            download::find_active_by_user_and_device(&self.pool, user_id, device_id, now)
                .await
                .map_err(DownloadServiceError::from)
        } else {
            download::find_active_by_user(&self.pool, user_id, now)
                .await
                .map_err(DownloadServiceError::from)
        }
    }

    /// Count active downloads for a user and device.
    ///
    /// Reserved for a future device-management screen showing download counts.
    pub async fn count_active(
        &self,
        user_id: UserId,
        device_id: &str,
    ) -> Result<i64, DownloadServiceError> {
        let now = now_secs();
        download::count_active_by_user_and_device(&self.pool, user_id, device_id, now)
            .await
            .map_err(DownloadServiceError::from)
    }

    /// Clean up all expired downloads — removes DB records and cached files.
    pub async fn cleanup_expired(&self) -> Result<usize, DownloadServiceError> {
        let now = now_secs();
        let expired = download::find_expired(&self.pool, now)
            .await
            .map_err(DownloadServiceError::from)?;

        let mut cleaned = 0;
        for record in &expired {
            let path = Path::new(&record.file_path);
            if path.exists() {
                let _ = tokio::fs::remove_file(path).await;
            }
            let _ = download::delete_by_id(self.wa()?, record.id.clone()).await;
            cleaned += 1;
        }

        Ok(cleaned)
    }

    // ------------------------------------------------------------------
    // Internals
    // ------------------------------------------------------------------

    /// The quality tiers available for an item's download: the source-aware
    /// HLS ladder (capped at the source resolution), or the fixed ladder when
    /// the item has not been probed.
    pub async fn download_tiers(
        &self,
        item_id: ItemId,
    ) -> Result<Vec<RenditionTier>, DownloadServiceError> {
        // 404 semantics for unknown/missing items.
        let item = media_item::find_by_id(&self.pool, item_id.clone())
            .await
            .map_err(DownloadServiceError::from)?;
        if item.missing_since.is_some() {
            return Err(DownloadServiceError::FileMissing(item_id.to_string()));
        }
        let tech = technical_info::find_optional_by_media_item_id(&self.pool, item_id)
            .await
            .map_err(|e| DownloadServiceError::DatabaseError(e.to_string()))?;
        Ok(match tech {
            Some(info) => {
                let width = info.resolution_width.unwrap_or(0).max(0) as u32;
                let height = info.resolution_height.unwrap_or(0).max(0) as u32;
                let tiers = resolve_tiers(width, height);
                if tiers.is_empty() {
                    RENDITION_LADDER.to_vec()
                } else {
                    tiers
                }
            }
            None => RENDITION_LADDER.to_vec(),
        })
    }

    /// Pick the rendition tier for a download: the source-aware ladder,
    /// narrowed to `requested` (defaulting to 720p, then the first available
    /// rung, then the fixed 720p rung). An unknown requested name is an error.
    async fn select_tier(
        &self,
        item_id: &ItemId,
        requested: Option<&str>,
    ) -> Result<RenditionTier, DownloadServiceError> {
        let tiers = self.download_tiers(item_id.clone()).await?;
        let fixed_720p = || {
            RENDITION_LADDER
                .iter()
                .find(|t| t.name == "720p")
                .cloned()
                .unwrap_or_else(|| RENDITION_LADDER[0].clone())
        };
        match requested {
            Some(name) => tiers
                .iter()
                .find(|t| t.name == name)
                .or_else(|| RENDITION_LADDER.iter().find(|t| t.name == name))
                .cloned()
                .ok_or_else(|| DownloadServiceError::InvalidTier(name.to_owned())),
            None => Ok(tiers
                .iter()
                .find(|t| t.name == "720p")
                .cloned()
                .or_else(|| tiers.first().cloned())
                .unwrap_or_else(fixed_720p)),
        }
    }

    async fn transcode_to_file(
        &self,
        input: &Path,
        output: &Path,
        tier: &RenditionTier,
        burn_in: Option<&Path>,
    ) -> Result<i64, DownloadServiceError> {
        // Arc::clone is required by acquire_owned which takes Arc<Self>.
        let _permit =
            self.semaphore.clone().acquire_owned().await.map_err(|_| {
                DownloadServiceError::Internal("download semaphore closed".to_owned())
            })?;

        mariner_media::transcode::transcode_download_rendition(input, output, tier, burn_in)
            .await
            .map_err(|e| match e {
                mariner_media::transcode::TranscodeError::TranscoderNotFound(_) => {
                    DownloadServiceError::TranscoderNotFound
                }
                mariner_media::transcode::TranscodeError::TranscodeFailed { status, stderr } => {
                    DownloadServiceError::TranscodeFailed(format!(
                        "ffmpeg exited with {status}: {stderr}"
                    ))
                }
                mariner_media::transcode::TranscodeError::SpawnError(e) => {
                    DownloadServiceError::TranscodeFailed(e)
                }
            })
    }
}

// ---------------------------------------------------------------------------
// ServedDownload
// ---------------------------------------------------------------------------

/// Metadata for serving a cached download file.
#[derive(Debug, Clone)]
pub struct ServedDownload {
    pub file_path: PathBuf,
    pub file_size: i64,
    pub filename: String,
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

fn sanitize_filename(s: &str) -> String {
    s.chars()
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

// ---------------------------------------------------------------------------
// Integration tests (require ffmpeg)
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support;
    use mariner_db::models::{media_item::NewMediaItem, user::NewUser, LibraryType};

    fn now() -> i64 {
        test_support::now_secs()
    }

    async fn seed_user(db: &test_support::TestDb) -> crate::UserId {
        let t = now();
        mariner_db::models::user::insert(
            &db.handle,
            &NewUser {
                username: "dl-test-user".to_owned(),
                password_hash: "$argon2id$v=19$m=65536,t=3,p=4$c29tZXNhbHQ$c29tZWhhc2g".to_owned(),
                display_name: None,
                is_admin: false,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert test user")
        .id
    }

    async fn seed_media_item(
        db: &test_support::TestDb,
        source_path: &std::path::Path,
    ) -> crate::ItemId {
        let t = now();
        let lib =
            test_support::seed_library(&db.handle, "dl-test-lib", LibraryType::Movie, "").await;

        let size = std::fs::metadata(source_path)
            .map(|m| m.len() as i64)
            .unwrap_or(0);

        mariner_db::models::media_item::insert(
            &db.handle,
            &NewMediaItem::builder()
                .library_id(lib.id)
                .path(source_path.to_string_lossy().to_string())
                .size(size)
                .mtime(t)
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("build NewMediaItem"),
        )
        .await
        .expect("insert media item")
        .id
    }

    /// Integration test: request a download, verify the transcoded file
    /// exists, and verify get_download returns correct metadata.
    /// Skips if ffmpeg is not on PATH.
    #[tokio::test]
    async fn download_request_produces_correct_rendition_and_tracks_metadata() {
        let has_ffmpeg = tokio::process::Command::new("ffmpeg")
            .arg("-version")
            .output()
            .await
            .map(|o| o.status.success())
            .unwrap_or(false);

        if !has_ffmpeg {
            eprintln!(
                "skipping download_request_produces_correct_rendition_and_tracks_metadata: \
                 ffmpeg not found"
            );
            return;
        }

        let tmp = tempfile::tempdir().expect("tempdir");
        let input = tmp.path().join("test_input.mp4");
        let cache_dir = tmp.path().join("downloads");

        // Generate a 2-second test video (640x480, 30fps, test pattern + tone).
        let gen_status = tokio::process::Command::new("ffmpeg")
            .args([
                "-f",
                "lavfi",
                "-i",
                "testsrc=duration=2:size=640x480:rate=30",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=2",
                "-c:v",
                "libx264",
                "-c:a",
                "aac",
                "-t",
                "2",
                "-y",
            ])
            .arg(&input)
            .status()
            .await
            .expect("failed to spawn ffmpeg for test input");

        if !gen_status.success() {
            eprintln!(
                "skipping download_request_produces_correct_rendition_and_tracks_metadata: \
                 failed to generate test input"
            );
            return;
        }

        let db = test_support::test_db().await;
        let user_id = seed_user(&db).await;
        let item_id = seed_media_item(&db, &input).await;

        let service = DownloadService::new(db.pool.clone(), cache_dir.clone(), 3600)
            .with_write_actor(db.handle.clone());
        let device_id = "test-device-001";

        // Request the download.
        let download = service
            .request_download(
                user_id.clone(),
                true,
                item_id.clone(),
                device_id,
                None,
                None,
            )
            .await
            .expect("request_download should succeed");

        // Verify DB record.
        assert_eq!(download.user_id, user_id);
        assert_eq!(download.media_item_id, item_id);
        assert_eq!(download.device_id, device_id);
        assert!(
            download.file_size > 0,
            "transcoded file should have positive size"
        );
        assert!(
            download.file_size < 2_000_000,
            "2s 720p video should be under 2MB, got {}",
            download.file_size
        );
        assert_eq!(
            download.id.to_string().len(),
            36,
            "download ID should be a UUID"
        );
        // The download id is the cache filename stem.
        assert!(
            download.file_path.contains(download.id.as_str()),
            "cache file path should contain the download UUID, got {}",
            download.file_path
        );
        let download_id = download.id.clone();

        // Verify the cached file exists.
        let file_path = std::path::PathBuf::from(&download.file_path);
        assert!(
            file_path.exists(),
            "cached download file should exist at {}",
            file_path.display()
        );

        let actual_size = std::fs::metadata(&file_path)
            .expect("stat cached file")
            .len() as i64;
        assert_eq!(
            actual_size, download.file_size,
            "stored file_size should match on-disk size"
        );

        // Verify get_download returns correct metadata.
        let served = service
            .get_download(user_id.clone(), download_id.clone())
            .await
            .expect("get_download should succeed");
        assert_eq!(served.file_path, file_path);
        assert_eq!(served.file_size, download.file_size);
        assert!(
            served.filename.ends_with(".mp4"),
            "filename should end with .mp4, got {}",
            served.filename
        );
        assert!(
            !served.filename.contains("/"),
            "filename should not contain path separators"
        );

        // Verify ownership enforcement: wrong user gets DownloadNotFound.
        let wrong_user = crate::UserId::new();
        let err = service
            .get_download(wrong_user, download_id.clone())
            .await
            .expect_err("wrong user should be rejected");
        assert!(
            matches!(&err, DownloadServiceError::DownloadNotFound(id) if id == &download_id.to_string()),
            "wrong user should get DownloadNotFound, got {:?}",
            err
        );

        // Verify delete_download removes the file.
        assert!(file_path.exists());
        service
            .delete_download(user_id.clone(), download_id.clone())
            .await
            .expect("delete_download should succeed");
        assert!(
            !file_path.exists(),
            "cached file should be removed after delete"
        );

        // Verify subsequent get_download returns DownloadNotFound.
        let err = service
            .get_download(user_id, download_id.clone())
            .await
            .expect_err("get after delete should fail");
        assert!(
            matches!(&err, DownloadServiceError::DownloadNotFound(id) if id == &download_id.to_string()),
            "get after delete should return DownloadNotFound, got {:?}",
            err
        );
    }
}
