//! HLS service — adaptive bitrate session orchestration.
//!
//! One business capability: orchestrate HLS transcoding sessions — create
//! session directories, spawn per-session ffmpeg processes with the fixed
//! rendition ladder, and manage session lifecycle (cleanup).
//!
//! Reuses the shared encoder mappings for video/audio codec selection and
//! NVENC hardware-acceleration fallback.

use crate::domain::{ItemId, UserId};
use crate::hls::{self, HlsError, RenditionTier};
use crate::models::error::ModelError;
use crate::models::technical_info;
use crate::parental::ContentRestriction;
use crate::services::parental::assert_item_viewable;
use crate::services::transcode::{audio_encoder_for, nvenc_video_encoder_for, video_encoder_for};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use thiserror::Error;
use tokio::sync::{watch, Semaphore};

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

    /// Another HLS session holds the single transcode slot.
    #[error("another HLS stream is currently being transcoded")]
    Busy,

    /// No live session with this id — or it belongs to another user.
    #[error("HLS session not found: {0}")]
    SessionNotFound(String),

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

/// How long an NVENC session gets to prove it can encode before the service
/// falls back to software. A healthy transcode runs for the whole media
/// duration and never exits within this window; a broken hardware encoder
/// fails in well under a second.
const HW_STARTUP_GRACE: std::time::Duration = std::time::Duration::from_secs(4);

/// How long an HLS session may go without any segment/playlist request
/// before its transcode is killed and the session dir removed. The serving
/// route refreshes the dir mtime on every request (and the player sends a
/// 30s keepalive while open), so this only fires for abandoned players and
/// crashed tabs — without it a stuck transcode would hold the single
/// transcode slot and block every new playback.
const IDLE_SESSION_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(180);

/// How often the session-lifetime task checks the dir mtime for idleness.
const IDLE_CHECK_INTERVAL: std::time::Duration = std::time::Duration::from_secs(30);

/// How long a session request waits for the single transcode slot before
/// failing with [`HlsServiceError::Busy`] — a bounded wait beats an
/// unbounded one when another session is actively playing.
const SESSION_SLOT_WAIT: std::time::Duration = std::time::Duration::from_secs(15);

/// Why the session-lifetime task killed a transcode before it finished.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Abort {
    /// The session dir went idle (abandoned player).
    Idle,
    /// The client asked to end the session (`DELETE /hls/{session_id}`).
    Cancelled,
}

/// A live HLS session's cancel handle, keyed by session id in
/// [`HlsService::sessions`]. `end_session` flips [`SessionEntry::cancel`] to
/// stop the transcode and release the transcode slot immediately — the
/// session task watches it alongside the idle check.
struct SessionEntry {
    /// The user who started the session — only they (or an admin) may end it.
    user_id: String,
    /// Set to `true` to ask the session task to kill the transcode.
    cancel: watch::Sender<bool>,
}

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
    /// Live sessions by id — `end_session` cancels a specific transcode, and
    /// each session task deregisters itself when it exits.
    sessions: Arc<tokio::sync::Mutex<HashMap<String, SessionEntry>>>,
}

/// Pick the video encoder for an HLS session: the NVENC equivalent when
/// hardware encoding is available and the codec maps, otherwise the
/// software encoder. The ladder is fixed H.264, so in practice this is
/// `h264_nvenc` vs `libx264`; the fallback also covers GPUs whose NVENC
/// lacks a codec mapping (vp8/vp9).
fn resolve_video_encoder(nvenc_available: bool, sw_encoder: &'static str) -> &'static str {
    if nvenc_available {
        nvenc_video_encoder_for(sw_encoder).unwrap_or(sw_encoder)
    } else {
        sw_encoder
    }
}

impl HlsService {
    /// Create an HLS service with software-only encoding.
    pub fn new(cache_dir: PathBuf, segment_ttl_seconds: u64) -> Self {
        Self {
            cache_dir,
            segment_ttl: Duration::from_secs(segment_ttl_seconds),
            semaphore: Arc::new(Semaphore::new(MAX_CONCURRENT_HLS)),
            nvenc_available: false,
            sessions: Arc::new(tokio::sync::Mutex::new(HashMap::new())),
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
        user_id: &UserId,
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

        let video_enc = resolve_video_encoder(self.nvenc_available, sw_video_enc);

        // Audio encoder: AAC for HLS (required by the spec for wide compatibility).
        let audio_enc = audio_encoder_for("aac")
            .ok_or_else(|| HlsServiceError::UnsupportedEncoder("aac".into()))?;

        let permit =
            tokio::time::timeout(SESSION_SLOT_WAIT, self.semaphore.clone().acquire_owned())
                .await
                .map_err(|_| HlsServiceError::Busy)?
                .map_err(|_| HlsError::SpawnError("HLS semaphore closed".into()))?;

        let mut session_dir = hls::create_session_dir(&self.cache_dir).await?;
        let mut session_id = session_dir
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("unknown")
            .to_string();

        let mut handle =
            hls::start_hls_transcode(file_path, &session_dir, &tiers, video_enc, audio_enc).await?;

        // A hardware encoder can fail at process start even when startup
        // detection listed it (GPU/driver mismatch inside a container). Give
        // an NVENC session a short grace period: if the transcode dies before
        // producing anything, retry once with software in a fresh session dir
        // so the client's session stays valid.
        if video_enc != sw_video_enc
            && hls::exited_early(&mut handle, HW_STARTUP_GRACE)
                .await
                .map_err(|e| HlsServiceError::Hls(hls::HlsError::IoError(e.to_string())))?
        {
            let exit_code = handle.try_wait().ok().flatten();
            let stderr = handle
                .stderr_tail_settled(std::time::Duration::from_secs(2))
                .await;
            tracing::warn!(
                session_id = %session_id,
                exit_code = ?exit_code,
                stderr = %stderr,
                "hardware encoder failed at startup; retrying HLS session with software encoding"
            );
            drop(handle); // kills the child and releases the session dir
            if let Err(e) = tokio::fs::remove_dir_all(&session_dir).await {
                tracing::warn!(
                    session_id = %session_id,
                    error = %e,
                    "failed to clean up failed HLS session dir"
                );
            }
            session_dir = hls::create_session_dir(&self.cache_dir).await?;
            session_id = session_dir
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("unknown")
                .to_string();
            handle =
                hls::start_hls_transcode(file_path, &session_dir, &tiers, sw_video_enc, audio_enc)
                    .await?;
        }

        // Clone for the background task before the string is consumed by the return value.
        let bg_session_id = session_id.clone();
        let bg_session_dir = session_dir.clone();

        // Touch the session directory so the cleanup task does not delete it
        // while ffmpeg is still writing segments (before any client requests).
        if let Err(e) = hls::touch_session_dir(&session_dir).await {
            tracing::warn!(
                session_id = %session_id,
                error = %e,
                "failed to touch HLS session dir after spawn"
            );
        }

        // Register the session so `end_session` can cancel it; the task
        // deregisters itself on any exit path.
        let (cancel_tx, cancel_rx) = watch::channel(false);
        {
            let mut sessions = self.sessions.lock().await;
            sessions.insert(
                bg_session_id.clone(),
                SessionEntry {
                    user_id: user_id.as_str().to_string(),
                    cancel: cancel_tx,
                },
            );
        }
        let sessions_registry = self.sessions.clone();

        tokio::spawn(async move {
            // The transcode slot stays held for the session's whole life: the
            // permit lives here, not in `start_session`, so concurrent
            // sessions are actually capped at MAX_CONCURRENT_HLS. It is
            // released when the transcode ends or the watchdog kills it.
            let _permit = permit;
            let mut cancel_rx = cancel_rx;

            let mut idle_check = tokio::time::interval(IDLE_CHECK_INTERVAL);
            idle_check.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            // `Err(Abort::…)` marks a watchdog kill; `Ok` carries the wait outcome.
            let outcome = loop {
                tokio::select! {
                    status = handle.wait() => break Ok(status),
                    _ = idle_check.tick() => {
                        if session_dir_idle(&bg_session_dir, IDLE_SESSION_TIMEOUT).await {
                            break Err(Abort::Idle);
                        }
                    }
                    _ = cancel_rx.changed() => {
                        if *cancel_rx.borrow() {
                            break Err(Abort::Cancelled);
                        }
                    }
                }
            };

            sessions_registry.lock().await.remove(&bg_session_id);

            match outcome {
                Err(Abort::Idle) => {
                    tracing::info!(
                        session_id = %bg_session_id,
                        idle_timeout_s = IDLE_SESSION_TIMEOUT.as_secs(),
                        "HLS session idle; killing transcode"
                    );
                    drop(handle); // Drop kills the child process.
                    if let Err(e) = tokio::fs::remove_dir_all(&bg_session_dir).await {
                        tracing::warn!(
                            session_id = %bg_session_id,
                            error = %e,
                            "failed to clean up idle HLS session dir"
                        );
                    }
                }
                Err(Abort::Cancelled) => {
                    tracing::info!(
                        session_id = %bg_session_id,
                        "HLS session ended by client; killing transcode"
                    );
                    drop(handle); // Drop kills the child process.
                    if let Err(e) = tokio::fs::remove_dir_all(&bg_session_dir).await {
                        tracing::warn!(
                            session_id = %bg_session_id,
                            error = %e,
                            "failed to clean up ended HLS session dir"
                        );
                    }
                }
                Ok(Ok(status)) if status.success() => {
                    tracing::info!(
                        session_id = %bg_session_id,
                        "HLS transcode completed successfully"
                    );
                }
                Ok(Ok(status)) => {
                    let stderr = handle
                        .stderr_tail_settled(std::time::Duration::from_secs(2))
                        .await;
                    tracing::warn!(
                        session_id = %bg_session_id,
                        exit_code = %status,
                        stderr = %stderr,
                        "HLS transcode exited with non-zero status"
                    );
                }
                Ok(Err(e)) => {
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

    /// End a live HLS session: stop its transcode, remove its session dir,
    /// and release the single transcode slot immediately. Only the session's
    /// owner (or an admin) can end it; an unknown or foreign session reports
    /// [`HlsServiceError::SessionNotFound`] so the endpoint never confirms
    /// whether a session exists.
    pub async fn end_session(
        &self,
        session_id: &str,
        user_id: &UserId,
        is_admin: bool,
    ) -> Result<(), HlsServiceError> {
        let mut sessions = self.sessions.lock().await;
        match sessions.remove(session_id) {
            Some(entry) if is_admin || entry.user_id == user_id.as_str() => {
                // Observed by the session task, which kills the transcode,
                // removes the dir, and drops its permit.
                let _ = entry.cancel.send(true);
                Ok(())
            }
            _ => Err(HlsServiceError::SessionNotFound(session_id.to_string())),
        }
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

/// Whether a session directory's mtime is older than `idle` — the serving
/// route refreshes it on every playlist/segment request, so an mtime past
/// the threshold means no client has touched the session. A missing
/// directory (cleaned up by the TTL task) counts as idle so the orphaned
/// transcode is reaped rather than left encoding to the end of the file.
async fn session_dir_idle(session_dir: &Path, idle: Duration) -> bool {
    match tokio::fs::metadata(session_dir).await {
        Ok(meta) => match meta.modified() {
            Ok(modified) => modified.elapsed().map(|age| age > idle).unwrap_or(false),
            Err(_) => false,
        },
        Err(_) => true,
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

    #[test]
    fn resolve_encoder_prefers_nvenc_when_available() {
        assert_eq!(resolve_video_encoder(true, "libx264"), "h264_nvenc");
        assert_eq!(resolve_video_encoder(true, "libx265"), "hevc_nvenc");
    }

    #[test]
    fn resolve_encoder_keeps_software_when_unavailable_or_unmapped() {
        assert_eq!(resolve_video_encoder(false, "libx264"), "libx264");
        // Codecs NVENC doesn't map (vp9) keep the software encoder even when
        // hardware is present — the runtime never crashes on a missing mapping.
        assert_eq!(resolve_video_encoder(true, "libvpx-vp9"), "libvpx-vp9");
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

    #[tokio::test]
    async fn session_dir_idle_tracks_dir_mtime() {
        let (_tmp, cache) = test_cache_dir();
        let dir = cache.join("sess");
        std::fs::create_dir_all(&dir).unwrap();

        // A freshly created dir (mtime = now) is not idle.
        assert!(!session_dir_idle(&dir, Duration::from_secs(60)).await);

        // Backdate the mtime past the threshold → idle.
        let old = std::time::SystemTime::now() - Duration::from_secs(300);
        std::fs::File::open(&dir)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(old))
            .unwrap();
        assert!(session_dir_idle(&dir, Duration::from_secs(60)).await);

        // A missing dir (already TTL-cleaned) counts as idle so the orphaned
        // transcode is reaped instead of encoding to the end of the file.
        assert!(session_dir_idle(&cache.join("gone"), Duration::from_secs(60)).await);
    }

    fn test_user(id: &str) -> UserId {
        UserId::parse_str(id).expect("valid user id")
    }

    async fn register_test_session(
        service: &HlsService,
        session_id: &str,
        owner: &str,
    ) -> watch::Receiver<bool> {
        let (tx, rx) = watch::channel(false);
        service.sessions.lock().await.insert(
            session_id.to_string(),
            SessionEntry {
                user_id: owner.to_string(),
                cancel: tx,
            },
        );
        rx
    }

    #[tokio::test]
    async fn end_session_cancels_an_owned_session() {
        let (_tmp, cache) = test_cache_dir();
        let service = HlsService::new(cache, 3600);
        let session_id = uuid::Uuid::new_v4().to_string();
        let mut rx = register_test_session(
            &service,
            &session_id,
            "550e8400-e29b-41d4-a716-446655440000",
        )
        .await;

        service
            .end_session(
                &session_id,
                &test_user("550e8400-e29b-41d4-a716-446655440000"),
                false,
            )
            .await
            .expect("owner can end their session");

        assert!(rx.changed().await.is_ok());
        assert!(*rx.borrow(), "cancel flag must flip");
    }

    #[tokio::test]
    async fn end_session_denies_other_users() {
        let (_tmp, cache) = test_cache_dir();
        let service = HlsService::new(cache, 3600);
        let session_id = uuid::Uuid::new_v4().to_string();
        let rx = register_test_session(
            &service,
            &session_id,
            "550e8400-e29b-41d4-a716-446655440000",
        )
        .await;

        let err = service
            .end_session(
                &session_id,
                &test_user("550e8400-e29b-41d4-a716-446655440001"),
                false,
            )
            .await
            .expect_err("a foreign user must not end the session");
        assert!(matches!(err, HlsServiceError::SessionNotFound(_)));
        assert!(!*rx.borrow(), "cancel flag must stay false");
    }

    #[tokio::test]
    async fn end_session_admin_can_end_any_session() {
        let (_tmp, cache) = test_cache_dir();
        let service = HlsService::new(cache, 3600);
        let session_id = uuid::Uuid::new_v4().to_string();
        let mut rx = register_test_session(
            &service,
            &session_id,
            "550e8400-e29b-41d4-a716-446655440000",
        )
        .await;

        service
            .end_session(
                &session_id,
                &test_user("550e8400-e29b-41d4-a716-446655440001"),
                true,
            )
            .await
            .expect("admin can end any session");
        assert!(rx.changed().await.is_ok());
    }

    #[tokio::test]
    async fn end_session_unknown_session_reports_not_found() {
        let (_tmp, cache) = test_cache_dir();
        let service = HlsService::new(cache, 3600);

        let err = service
            .end_session(
                "no-such-session",
                &test_user("550e8400-e29b-41d4-a716-446655440000"),
                false,
            )
            .await
            .expect_err("unknown session must be reported");
        assert!(matches!(err, HlsServiceError::SessionNotFound(_)));
    }
}
