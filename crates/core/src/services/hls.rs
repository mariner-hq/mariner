//! HLS service — adaptive bitrate session orchestration.
//!
//! One business capability: orchestrate HLS transcoding sessions — create
//! session directories, spawn per-session ffmpeg processes with the fixed
//! rendition ladder, and manage session lifecycle (cleanup).
//!
//! Reuses the shared encoder mappings for video/audio codec selection and
//! NVENC hardware-acceleration fallback.

use crate::domain::ItemId;
use crate::hls::{self, HlsError, RenditionTier};
use crate::models::error::ModelError;
use crate::models::technical_info;
use crate::parental::ContentRestriction;
use crate::services::parental::assert_item_viewable;
use crate::services::transcode::{audio_encoder_for, nvenc_video_encoder_for, video_encoder_for};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use thiserror::Error;
use tokio::sync::Semaphore;

// ---------------------------------------------------------------------------
// Public types
// ---------------------------------------------------------------------------

/// Information about a running HLS session returned to the API handler.
#[derive(Debug, Clone)]
pub struct HlsSessionInfo {
    /// The session UUID.
    pub session_id: String,
    /// The session directory on disk.
    pub session_dir: PathBuf,
    /// Absolute path to the master playlist.
    pub master_playlist_path: PathBuf,
    /// The active rendition tiers for this session (capped at source resolution).
    pub tiers: Vec<&'static RenditionTier>,
}

/// Errors from the HLS service layer.
#[derive(Error, Debug)]
pub enum HlsServiceError {
    /// The underlying HLS/ffmpeg layer returned an error.
    #[error(transparent)]
    Hls(#[from] HlsError),

    /// The media item does not exist (or is restricted).
    #[error("media item not found: {0}")]
    ItemNotFound(String),

    /// The item was not found or a database error occurred.
    #[error("database error: {0}")]
    Database(String),

    /// No tiers are active for this source (resolution too low).
    #[error("source resolution too low for any rendition tier")]
    NoActiveTiers,

    /// The encoder for the requested codec is not supported.
    #[error("unsupported encoder: {0}")]
    UnsupportedEncoder(String),
}

// ---------------------------------------------------------------------------
// HlsService
// ---------------------------------------------------------------------------

/// Maximum number of concurrent HLS transcode sessions.
///
/// Each HLS session is one ffmpeg process encoding multiple renditions —
/// more expensive than a single-profile transcode. Limit to 1 concurrent
/// session to avoid resource exhaustion (same semaphore pattern as
/// `TranscodeService`).
const MAX_CONCURRENT_HLS: usize = 1;

/// HLS adaptive-bitrate streaming capability.
///
/// Owns the cache directory, TTL policy, and NVENC availability flag.
/// Session directories are created under `cache_dir` with UUID names.
#[derive(Clone)]
pub struct HlsService {
    cache_dir: PathBuf,
    segment_ttl: Duration,
    semaphore: Arc<Semaphore>,
    nvenc_available: bool,
}

impl HlsService {
    /// Create an HLS service with software-only encoding.
    pub fn new(cache_dir: PathBuf, segment_ttl_seconds: u64) -> Self {
        Self {
            cache_dir,
            segment_ttl: Duration::from_secs(segment_ttl_seconds),
            semaphore: Arc::new(Semaphore::new(MAX_CONCURRENT_HLS)),
            nvenc_available: false,
        }
    }

    /// Mark NVENC as available (called after startup detection).
    pub fn with_nvenc(mut self) -> Self {
        self.nvenc_available = true;
        self
    }

    /// Access the cache directory (for the serving route).
    pub fn cache_dir(&self) -> &Path {
        &self.cache_dir
    }

    /// Access the segment TTL (for the cleanup background task).
    pub fn segment_ttl(&self) -> Duration {
        self.segment_ttl
    }

    /// Start an HLS transcoding session for a media item.
    ///
    /// 1. Fetches technical info to determine source resolution and codecs.
    /// 2. Filters the rendition ladder to active tiers (capped at source height).
    /// 3. Resolves the video encoder (NVENC if available and compatible, else software).
    /// 4. Creates the session directory and spawns ffmpeg.
    ///
    /// Returns [`HlsSessionInfo`] immediately — ffmpeg runs in the background.
    /// The caller should NOT await the handle; it is stored in-memory for
    /// cleanup/lifecycle management. A `restriction` rejects restricted items
    /// (defense in depth — the streaming handler already checks via
    /// `resolve_metadata`).
    pub async fn start_session(
        &self,
        pool: &sqlx::SqlitePool,
        item_id: ItemId,
        file_path: &Path,
        restriction: Option<&ContentRestriction>,
    ) -> Result<HlsSessionInfo, HlsServiceError> {
        assert_item_viewable(pool, restriction, item_id.clone())
            .await
            .map_err(|e| match e {
                ModelError::MediaItemNotFound(_) => HlsServiceError::ItemNotFound(e.to_string()),
                other => HlsServiceError::Database(other.to_string()),
            })?;

        let tech_info = technical_info::find_optional_by_media_item_id(pool, item_id)
            .await
            .map_err(|e| HlsServiceError::Database(e.to_string()))?;

        let source_height = tech_info
            .as_ref()
            .and_then(|t| t.resolution_height)
            .map(|h| h as u32)
            .unwrap_or(0);

        let tiers = hls::active_tiers(source_height);
        if tiers.is_empty() {
            return Err(HlsServiceError::NoActiveTiers);
        }

        // Resolve video encoder: prefer NVENC if available and codec-compatible.
        // Default to h264 software encoder for HLS (widest client compatibility).
        let sw_video_enc = video_encoder_for("h264")
            .ok_or_else(|| HlsServiceError::UnsupportedEncoder("h264".into()))?;

        let video_enc = if self.nvenc_available {
            nvenc_video_encoder_for(sw_video_enc).unwrap_or(sw_video_enc)
        } else {
            sw_video_enc
        };

        // Audio encoder: AAC for HLS (required by the spec for wide compatibility).
        let audio_enc = audio_encoder_for("aac")
            .ok_or_else(|| HlsServiceError::UnsupportedEncoder("aac".into()))?;

        let _permit = self
            .semaphore
            .acquire()
            .await
            .map_err(|_| HlsError::SpawnError("HLS semaphore closed".into()))?;

        let session_dir = hls::create_session_dir(&self.cache_dir).await?;
        let session_id = session_dir
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("unknown")
            .to_string();

        // Clone for the background task before the string is consumed by the return value.
        let bg_session_id = session_id.clone();

        let handle =
            hls::start_hls_transcode(file_path, &session_dir, &tiers, video_enc, audio_enc).await?;

        // Touch the session directory so the cleanup task does not delete it
        // while ffmpeg is still writing segments (before any client requests).
        if let Err(e) = hls::touch_session_dir(&session_dir).await {
            tracing::warn!(
                session_id = %session_id,
                error = %e,
                "failed to touch HLS session dir after spawn"
            );
        }

        tokio::spawn(async move {
            match handle.wait().await {
                Ok(status) if status.success() => {
                    tracing::info!(
                        session_id = %bg_session_id,
                        "HLS transcode completed successfully"
                    );
                }
                Ok(status) => {
                    tracing::warn!(
                        session_id = %bg_session_id,
                        exit_code = %status,
                        "HLS transcode exited with non-zero status"
                    );
                }
                Err(e) => {
                    tracing::error!(
                        session_id = %bg_session_id,
                        error = %e,
                        "HLS transcode process error"
                    );
                }
            }
        });

        let master_playlist_path = session_dir.join("master.m3u8");

        Ok(HlsSessionInfo {
            session_id,
            session_dir,
            master_playlist_path,
            tiers,
        })
    }

    /// Resolve the session directory for a given session ID.
    ///
    /// Resolve the directory for a session id.
    ///
    /// Returns `None` when `session_id` is not a well-formed UUID — the
    /// serving route maps that to 404. Never join raw URL input into the
    /// cache path: a `..` segment would escape the cache dir and defeat the
    /// traversal guard in the serving route.
    pub fn session_dir(&self, session_id: &str) -> Option<PathBuf> {
        hls::is_valid_session_id(session_id).then(|| self.cache_dir.join(session_id))
    }

    /// Clean up expired HLS session directories.
    ///
    /// Returns the number of directories removed. Called periodically
    /// by the background cleanup task in the binary crate.
    pub async fn cleanup_expired(&self) -> Result<u64, HlsServiceError> {
        hls::cleanup_expired(&self.cache_dir, self.segment_ttl)
            .await
            .map_err(Into::into)
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn test_cache_dir() -> (TempDir, PathBuf) {
        let tmp = tempfile::tempdir().expect("tempdir");
        let cache = tmp.path().join("hls");
        std::fs::create_dir_all(&cache).unwrap();
        (tmp, cache)
    }

    #[test]
    fn service_creates_with_defaults() {
        let (_tmp, cache) = test_cache_dir();
        let service = HlsService::new(cache.clone(), 3600);
        assert_eq!(service.cache_dir(), cache.as_path());
        assert_eq!(service.segment_ttl(), Duration::from_secs(3600));
    }

    #[test]
    fn session_dir_resolves_correctly() {
        let (_tmp, cache) = test_cache_dir();
        let service = HlsService::new(cache.clone(), 3600);
        let id = uuid::Uuid::new_v4().to_string();
        assert_eq!(service.session_dir(&id), Some(cache.join(id)));
    }

    #[test]
    fn session_dir_rejects_non_uuid_segments() {
        let (_tmp, cache) = test_cache_dir();
        let service = HlsService::new(cache.clone(), 3600);
        // Path traversal / junk segments must never resolve to a path.
        assert_eq!(service.session_dir(".."), None);
        assert_eq!(service.session_dir("abc123"), None);
        assert_eq!(service.session_dir(""), None);
    }

    #[test]
    fn with_nvenc_sets_flag() {
        let (_tmp, cache) = test_cache_dir();
        let service = HlsService::new(cache, 3600).with_nvenc();
        assert!(service.nvenc_available);
    }

    #[tokio::test]
    async fn cleanup_returns_zero_for_empty_cache() {
        let (_tmp, cache) = test_cache_dir();
        let service = HlsService::new(cache, 1); // 1-second TTL
        let removed = service
            .cleanup_expired()
            .await
            .expect("cleanup should succeed");
        assert_eq!(removed, 0);
    }
}
