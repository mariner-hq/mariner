//! HLS service — adaptive bitrate session orchestration.
//!
//! One business capability: orchestrate HLS transcoding sessions — create
//! session directories, spawn per-session ffmpeg processes with the fixed
//! rendition ladder, and manage session lifecycle (cleanup).
//!
//! Reuses the shared encoder mappings for video/audio codec selection and
//! NVENC hardware-acceleration fallback.

use crate::domain::{ItemId, LibraryId, UserId};
use crate::events::{EventBus, StreamStarted};
use crate::hardware::H264Encoder;
use crate::hls::{self, HlsError, RenditionTier};
use crate::models::error::ModelError;
use crate::models::{media_item, technical_info};
use crate::parental::ContentRestriction;
use crate::services::access;
use crate::services::parental::assert_item_viewable;
use crate::services::transcode::{audio_encoder_for, video_encoder_for};
use crate::services::{
    PlaybackService, PlaybackSessionOptions, ServiceError, StreamError, StreamMetadata,
    StreamService,
};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use thiserror::Error;
use tokio::sync::{watch, Mutex, OwnedSemaphorePermit, Semaphore};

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
    /// The active rendition tiers for this session (capped at source
    /// resolution; a single "source" passthrough tier below the ladder floor).
    pub tiers: Vec<RenditionTier>,
}

/// Who wants to play what — the request context for
/// [`HlsService::start_playback_session`] (ADR-020: a cohesive object instead
/// of a growing argument list, mirroring how browse/stream take viewer+admin).
#[derive(Debug, Clone)]
pub struct PlaybackRequest {
    /// The media item to stream.
    pub item_id: ItemId,
    /// The authenticated user starting playback.
    pub user_id: UserId,
    /// Admin bypass for the MAR-033 library-grant check.
    pub is_admin: bool,
    /// Parental-content restriction for this session (restricted items report
    /// as not found).
    pub restriction: Option<ContentRestriction>,
}

/// Outcome of a full playback-session start
/// ([`HlsService::start_playback_session`]) — everything the API layer needs
/// to build the response, plus the effective start/duration the client must
/// report to the seek bar.
#[derive(Debug, Clone)]
pub struct StartedHlsSession {
    /// The running HLS session.
    pub info: HlsSessionInfo,
    /// The clamped start offset actually used for the transcode.
    pub start_seconds: f64,
    /// The item's probed duration (0 when not probed yet).
    pub duration_seconds: f64,
}

/// Who an HLS session belongs to — the owner plus the item's library (the
/// serving route re-checks the MAR-033 grant against it on every request).
/// ADR-020: keeps [`HlsService::start_session`]'s signature readable.
#[derive(Debug, Clone)]
pub struct HlsSessionOwner {
    /// The user who started the session.
    pub user_id: UserId,
    /// The library the session's item belongs to.
    pub library_id: LibraryId,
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

    /// Item metadata resolution failed (missing item, missing file, or a
    /// database error) — maps to the same status codes as the streaming route.
    #[error(transparent)]
    Stream(#[from] StreamError),

    /// Recording the playback row failed after the transcode started (the
    /// session is compensated/ended before this surfaces).
    #[error(transparent)]
    Playback(#[from] ServiceError),
}

// ---------------------------------------------------------------------------
// HlsService
// ---------------------------------------------------------------------------

/// The default HLS transcode slot count when none is configured (see
/// `hls.max_concurrent_sessions` in the config). Each HLS session is one
/// ffmpeg process encoding multiple renditions — more expensive than a
/// single-profile transcode — so the conservative default is 1; admins raise
/// it for hardware that can handle concurrent ladder encodes.
const DEFAULT_MAX_CONCURRENT_HLS: usize = 1;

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
    /// The item being transcoded — the trickplay politeness gate uses it to
    /// let the watched item's preview generate during playback while
    /// deferring everything else.
    item_id: ItemId,
    /// Set when the transcode task finishes (success or error). The entry
    /// then lingers ONLY for serving/ownership checks (seek-back after the
    /// transcode, grant re-checks) until `cleanup_expired` removes it — it
    /// must not count as active playback, or the trickplay politeness gate
    /// would keep deferring generation long after playback ended.
    completed: bool,
    /// The user who started the session — only they (or an admin) may end it.
    user_id: String,
    /// The library the session's item belongs to — re-checked against the
    /// user's grants on every serve, so a revoked grant cuts the session off
    /// immediately instead of after the transcode finishes.
    library_id: LibraryId,
    /// The client's per-tab/device identity: a new session from the SAME
    /// client replaces (cancels) that client's old session, while sessions
    /// from other tabs/devices are left alone. `None` for clients that don't
    /// send one (legacy/third-party) — those never cancel anything.
    client_id: Option<String>,
    /// Set to `true` to ask the session task to kill the transcode.
    cancel: watch::Sender<bool>,
}

/// Per-session start options (ADR-020: a cohesive parameter object instead
/// of a growing argument list).
#[derive(Debug, Clone, Default)]
pub struct HlsSessionOptions {
    /// Where in the source the lazy transcode begins (resume / far seeks):
    /// the playlist window starts there, so a client that seeks back before
    /// it must start a new session. `0` = from the beginning.
    pub start_seconds: f64,
    /// The client's per-tab/device identity (opaque): a new session cancels
    /// that client's previous session (quick back/forward navigation replaces
    /// the same tab's stream) but never touches other tabs/devices.
    pub client_id: Option<String>,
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
    /// Configured concurrent-session cap (see `hls.max_concurrent_sessions`).
    max_concurrent: usize,
    /// Configured per-user cap (see `hls.max_sessions_per_user`): one user's
    /// tabs/devices must not be able to hold every transcode slot.
    max_per_user: usize,
    /// One semaphore per user with `max_per_user` permits, each held exactly
    /// as long as the global one (released when the transcode ends or the
    /// watchdog kills it). Entries with all permits available are pruned by
    /// `cleanup_expired`.
    per_user: Arc<Mutex<HashMap<String, Arc<Semaphore>>>>,
    /// The resolved video encoder for the HLS ladder (software `libx264` by
    /// default, or a hardware mechanism from `[hardware]`), including its
    /// per-mechanism device flags.
    encoder: H264Encoder,
    /// Sessions by id — `end_session` cancels a specific transcode, and
    /// each session task deregisters itself when it exits. Completed sessions
    /// keep their entry for serving/ownership checks until the TTL cleanup;
    /// `active_sessions()`/`is_item_active()` count only live (non-completed)
    /// entries.
    sessions: Arc<Mutex<HashMap<String, SessionEntry>>>,
}

impl HlsService {
    /// Create an HLS service with software-only encoding and `max_concurrent`
    /// concurrent transcode sessions (each session is one ffmpeg process
    /// encoding the whole rendition ladder). `max_sessions_per_user` caps how
    /// many of those sessions a single user may hold at once.
    pub fn new(
        cache_dir: PathBuf,
        segment_ttl_seconds: u64,
        max_concurrent: usize,
        max_sessions_per_user: usize,
    ) -> Self {
        // Same 1–64 bounds the config validation enforces — the constructor
        // clamps defensively for non-config callers (tests, embedded use).
        let max_concurrent = max_concurrent.clamp(DEFAULT_MAX_CONCURRENT_HLS, 64);
        let max_per_user = max_sessions_per_user.clamp(1, 64);
        // Canonical base so the serving route's traversal guard can compare
        // canonical paths without re-realpath'ing the session dir per request.
        // Create the dir first (idempotent) so every caller — including the
        // AppState default, which passes a hardcoded `./data/hls` — gets a
        // working canonical base instead of a warning + a relative base that
        // breaks the guard's starts_with check. Warn only if creation itself
        // fails (e.g. unwritable mount), which is a genuine problem.
        if let Err(e) = std::fs::create_dir_all(&cache_dir) {
            tracing::warn!(
                "cannot create HLS cache dir {}: {e} — HLS requests will be \
                 rejected until the directory exists",
                cache_dir.display()
            );
        }
        let cache_dir = match std::fs::canonicalize(&cache_dir) {
            Ok(canon) => canon,
            Err(e) => {
                tracing::warn!(
                    "cannot canonicalize HLS cache dir {}: {e} — the session \
                     traversal guard needs a canonical base; HLS requests will \
                     be rejected",
                    cache_dir.display()
                );
                cache_dir
            }
        };
        Self {
            cache_dir,
            segment_ttl: Duration::from_secs(segment_ttl_seconds),
            semaphore: Arc::new(Semaphore::new(max_concurrent)),
            max_concurrent,
            max_per_user,
            per_user: Arc::new(Mutex::new(HashMap::new())),
            encoder: H264Encoder::software(),
            sessions: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    /// Select the video encoder for the HLS ladder from a resolved hardware
    /// profile (called after startup detection).
    pub fn with_encoder(mut self, encoder: H264Encoder) -> Self {
        self.encoder = encoder;
        self
    }

    /// Mark NVENC as available with the default H.264 NVENC encoder (used by
    /// tests that want the hardware path without constructing a profile).
    pub fn with_nvenc(mut self) -> Self {
        use crate::config::HardwareAccelSelection;
        self.encoder = crate::hardware::h264_encoder(&HardwareAccelSelection {
            enabled: true,
            device: "nvenc:0".into(),
        });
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

    /// The configured number of concurrent transcode sessions.
    pub fn max_concurrent(&self) -> usize {
        self.max_concurrent
    }

    /// The configured per-user cap on concurrent transcode sessions.
    pub fn max_per_user(&self) -> usize {
        self.max_per_user
    }

    /// How many transcode sessions are currently LIVE — the politeness
    /// signal background trickplay generation consults before starting a
    /// job. Completed sessions keep their registry entry for serving/ownership
    /// checks until the TTL cleanup, but they are excluded here (and from
    /// [`is_item_active`](Self::is_item_active)): playback is over, so they
    /// must not defer generation. Sync via `try_lock`: brief contention with a
    /// session start/stop reports "none", which merely lets generation proceed
    /// (the pool is bounded and non-blocking either way).
    pub fn active_sessions(&self) -> usize {
        self.sessions
            .try_lock()
            .map(|s| s.values().filter(|entry| !entry.completed).count())
            .unwrap_or(0)
    }

    /// Whether any LIVE HLS session is transcoding this item. The trickplay
    /// politeness gate runs generation for the item being watched even while
    /// playback is live, and defers every other item's generation. Completed
    /// (linger-for-serving) entries are excluded.
    pub fn is_item_active(&self, item_id: &ItemId) -> bool {
        self.sessions
            .try_lock()
            .map(|s| {
                s.values()
                    .any(|entry| !entry.completed && entry.item_id == *item_id)
            })
            .unwrap_or(false)
    }

    /// Acquire one of `user_id`'s per-user transcode permits (cap
    /// `hls.max_sessions_per_user`). Same `SESSION_SLOT_WAIT` timeout as the
    /// global pool — a same-client session was cancelled just before, so its
    /// permit frees within the window (the quick-reopen path).
    async fn acquire_per_user(
        &self,
        user_id: &str,
    ) -> Result<OwnedSemaphorePermit, HlsServiceError> {
        let semaphore = {
            let mut map = self.per_user.lock().await;
            map.entry(user_id.to_string())
                .or_insert_with(|| Arc::new(Semaphore::new(self.max_per_user)))
                .clone()
        };
        tokio::time::timeout(SESSION_SLOT_WAIT, semaphore.acquire_owned())
            .await
            .map_err(|_| HlsServiceError::Busy)?
            .map_err(|_| HlsError::SpawnError("HLS per-user semaphore closed".into()).into())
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
    /// `resolve_metadata`). `options` carries the start position and the
    /// client identity (see [`HlsSessionOptions`]).
    pub async fn start_session(
        &self,
        pool: &sqlx::SqlitePool,
        item_id: ItemId,
        file_path: &Path,
        restriction: Option<&ContentRestriction>,
        owner: HlsSessionOwner,
        options: HlsSessionOptions,
    ) -> Result<HlsSessionInfo, HlsServiceError> {
        assert_item_viewable(pool, restriction, item_id.clone())
            .await
            .map_err(|e| match e {
                ModelError::MediaItemNotFound(_) => HlsServiceError::ItemNotFound(e.to_string()),
                other => HlsServiceError::Database(other.to_string()),
            })?;

        let tech_info = technical_info::find_optional_by_media_item_id(pool, item_id.clone())
            .await
            .map_err(|e| HlsServiceError::Database(e.to_string()))?;

        let source_height = tech_info
            .as_ref()
            .and_then(|t| t.resolution_height)
            .map(|h| h as u32)
            .unwrap_or(0);
        let source_width = tech_info
            .as_ref()
            .and_then(|t| t.resolution_width)
            .map(|w| w as u32)
            .unwrap_or(0);

        // Downscale tiers that fit the source — or, when the source is below
        // the ladder floor (SD content, e.g. a 720×404 FLV), a passthrough
        // tier at source resolution so the session always has at least one
        // rung (Issue 10). Unknown source height keeps the old NoActiveTiers.
        let tiers = hls::resolve_tiers(source_width, source_height);
        if tiers.is_empty() {
            return Err(HlsServiceError::NoActiveTiers);
        }

        // Resolve the H.264 encoder for the ladder from the configured
        // `[hardware]` profile (software `libx264` unless a hardware mechanism
        // was selected and probed at startup). The fallback below re-checks
        // per session in case a hardware encoder dies at spawn.
        let sw_video_enc: &str = video_encoder_for("h264")
            .ok_or_else(|| HlsServiceError::UnsupportedEncoder("h264".into()))?;
        let encoder = self.encoder.clone();
        let video_enc = encoder.name;

        // Audio encoder: AAC for HLS (required by the spec for wide compatibility).
        let audio_enc = audio_encoder_for("aac")
            .ok_or_else(|| HlsServiceError::UnsupportedEncoder("aac".into()))?;

        // A new session replaces the same client's previous session (quick
        // back/forward navigation re-opens the same tab) before waiting for
        // the slot, so the old transcode shuts down and drops its permit
        // while this request waits — the wait succeeds in milliseconds
        // instead of timing out with Busy. Other tabs/devices (different
        // client ids) are left alone: they hold their own slots.
        self.cancel_sessions_for_client(owner.user_id.as_str(), options.client_id.as_deref())
            .await;

        // Per-user cap first (the stricter limit): the same-client session
        // was just cancelled, so its permit frees within the wait window — the
        // quick-reopen path behaves exactly like the global slot wait.
        let user_permit = self.acquire_per_user(owner.user_id.as_str()).await?;

        let permit =
            match tokio::time::timeout(SESSION_SLOT_WAIT, self.semaphore.clone().acquire_owned())
                .await
            {
                Ok(Ok(permit)) => permit,
                Ok(Err(_)) => {
                    drop(user_permit);
                    return Err(HlsError::SpawnError("HLS semaphore closed".into()).into());
                }
                Err(_) => {
                    drop(user_permit);
                    return Err(HlsServiceError::Busy);
                }
            };

        let mut session_dir = hls::create_session_dir(&self.cache_dir).await?;
        let mut session_id = session_dir
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("unknown")
            .to_string();

        let mut handle = hls::start_hls_transcode(
            file_path,
            &session_dir,
            &tiers,
            &encoder,
            audio_enc,
            options.start_seconds,
        )
        .await?;

        // A hardware encoder can fail at process start even when startup
        // detection listed it (GPU/driver mismatch inside a container). Give
        // an NVENC session a short grace period: if the transcode dies before
        // producing anything, retry once with software in a fresh session dir
        // so the client's session stays valid.
        let mut fell_back_to_software = false;
        if video_enc != sw_video_enc
            && hls::exited_early(&mut handle, HW_STARTUP_GRACE)
                .await
                .map_err(|e| HlsServiceError::Hls(hls::HlsError::IoError(e.to_string())))?
        {
            fell_back_to_software = true;
            let exit_code = handle.try_wait().ok().flatten();
            let stderr = handle
                .stderr_tail_settled(std::time::Duration::from_secs(2))
                .await;
            tracing::warn!(
                session_id = %session_id,
                exit_code = ?exit_code,
                stderr = %stderr,
                "hardware encoder/decode failed at startup; retrying HLS session with software (encode and decode)"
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
            handle = hls::start_hls_transcode(
                file_path,
                &session_dir,
                &tiers,
                &crate::hardware::H264Encoder::software(),
                audio_enc,
                options.start_seconds,
            )
            .await?;
        }

        // Effective decode mode for this session — the per-session confirmation
        // that MAR-121's hardware decode is in play (or that a startup failure
        // dropped the whole session to software). The boot log's "HLS hardware
        // decode available" gates the pipeline; this line proves the running
        // session actually uses it.
        let (session_encoder, session_hwdecode) = if fell_back_to_software {
            (sw_video_enc, false)
        } else {
            (encoder.name, encoder.hw_decode_enabled())
        };
        tracing::info!(
            session_id = %session_id,
            encoder = session_encoder,
            hwdecode = session_hwdecode,
            "HLS session started"
        );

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
        // deregisters itself on any exit path. `library_id` is stored so the
        // serving route can re-check the MAR-033 grant on every request.
        let (cancel_tx, cancel_rx) = watch::channel(false);
        {
            let mut sessions = self.sessions.lock().await;
            sessions.insert(
                bg_session_id.clone(),
                SessionEntry {
                    item_id: item_id.clone(),
                    completed: false,
                    user_id: owner.user_id.as_str().to_string(),
                    library_id: owner.library_id,
                    client_id: options.client_id,
                    cancel: cancel_tx,
                },
            );
        }
        let sessions_registry = self.sessions.clone();
        // The source path is read by the transcode; the cleanup task drops its
        // pages at session end (the spawn closure below is `move`).
        let bg_file_path = file_path.to_path_buf();

        tokio::spawn(async move {
            // The transcode slot stays held for the session's whole life: the
            // permits live here, not in `start_session`, so concurrent
            // sessions are actually capped at MAX_CONCURRENT_HLS (global) and
            // at `max_sessions_per_user` (per user). They are released when
            // the transcode ends or the watchdog kills it.
            let _user_permit = user_permit;
            let _permit = permit;
            let mut cancel_rx = Some(cancel_rx);

            let mut idle_check = tokio::time::interval(IDLE_CHECK_INTERVAL);
            idle_check.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            // `Err(Abort::…)` marks a watchdog kill; `Ok` carries the wait outcome.
            let outcome = loop {
                let cancelled = tokio::select! {
                    status = handle.wait() => break Ok(status),
                    _ = idle_check.tick() => {
                        if session_dir_idle(&bg_session_dir, IDLE_SESSION_TIMEOUT).await {
                            break Err(Abort::Idle);
                        }
                        continue;
                    }
                    changed = async {
                        match cancel_rx.as_mut() {
                            Some(rx) => match rx.changed().await {
                                Ok(()) => Some(*rx.borrow()),
                                Err(_) => {
                                    // The sender was dropped without a value
                                    // (the registry entry vanished) — the
                                    // channel can never yield again, so
                                    // disarm the arm: an always-Ready select
                                    // branch would busy-spin this loop, and
                                    // `borrow()` on a closed channel panics.
                                    cancel_rx = None;
                                    None
                                }
                            },
                            None => std::future::pending().await,
                        }
                    } => changed,
                };
                if let Some(true) = cancelled {
                    break Err(Abort::Cancelled);
                }
            };

            // The registry entry outlives the task for COMPLETED sessions:
            // the serving route checks ownership against it while the dir is
            // still servable (seek-back after the transcode finishes), and
            // `cleanup_expired` removes dir + entry together when the TTL
            // passes. Killed sessions (idle/cancelled) drop the entry right
            // after their dir is gone.
            let drop_entry = match outcome {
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
                    true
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
                    true
                }
                Ok(Ok(status)) if status.success() => {
                    tracing::info!(
                        session_id = %bg_session_id,
                        "HLS transcode completed successfully"
                    );
                    false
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
                    false
                }
                Ok(Err(e)) => {
                    tracing::error!(
                        session_id = %bg_session_id,
                        error = %e,
                        "HLS transcode process error"
                    );
                    false
                }
            };
            // The transcode read the whole source (or a long prefix); evict
            // its pages from the cgroup's file cache so an evening of
            // playback doesn't leave multi-GB of reclaimable-but-counted
            // memory behind (same rationale as the probe/trickplay drops).
            crate::util::drop_file_page_cache(&bg_file_path);
            if drop_entry {
                sessions_registry.lock().await.remove(&bg_session_id);
            } else {
                // The entry outlives the task (serving/ownership checks), but
                // playback is over — mark it completed so `active_sessions` /
                // `is_item_active` stop counting it: the trickplay politeness
                // gate must not keep deferring generation (including the
                // just-finished item's own regeneration) until the TTL
                // cleanup removes the entry.
                if let Some(entry) = sessions_registry.lock().await.get_mut(&bg_session_id) {
                    entry.completed = true;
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

    /// Orchestrate a full playback-session start (ADR-022: the use case lives
    /// in the service, not the handler): resolve the item metadata, clamp the
    /// start position, start the transcode (holding the slot), record the
    /// playback row, and publish the stream event — compensating by ending the
    /// session when a later step fails so a Busy failure never leaves a
    /// playback row and a DB hiccup never holds the transcode slot.
    ///
    /// `options.start_seconds` must already be validated by the caller
    /// (finite, non-negative) — the clamp against the probed duration and the
    /// absolute bound is applied here.
    pub async fn start_playback_session(
        &self,
        stream: &StreamService,
        playback: &PlaybackService,
        events: &EventBus,
        request: PlaybackRequest,
        options: HlsSessionOptions,
    ) -> Result<StartedHlsSession, HlsServiceError> {
        let PlaybackRequest {
            item_id,
            user_id,
            is_admin,
            restriction,
        } = request;

        // Resolve item metadata (validates the item exists, the file is
        // present, and — for restricted sessions — the item is viewable; the
        // grant check is part of resolve_metadata's viewer path).
        let meta: StreamMetadata = stream
            .resolve_metadata(
                item_id.clone(),
                restriction.as_ref(),
                Some((&user_id, is_admin)),
            )
            .await?;

        // The library id is stored on the session so the serving route can
        // re-check the MAR-033 grant on every segment/playlist request (a
        // revoked grant must cut an ongoing session off, not just block new
        // ones). The item was just resolved above, so a failure here is a DB
        // race, not a missing row.
        let library_id = media_item::find_by_id(&stream.pool(), item_id.clone())
            .await
            .map_err(|e| HlsServiceError::Database(e.to_string()))?
            .library_id;

        let file_path = Path::new(&meta.file_path);

        // Clamp the start to the probed duration when known, and to a sane
        // absolute bound otherwise: seeking past the end would only make
        // ffmpeg fail fast, and a pathological value (e.g. 1e308) would build
        // a multi-hundred-character `-ss` argument.
        const MAX_HLS_START_SECONDS: f64 = 10.0 * 365.25 * 24.0 * 3600.0;
        let start_seconds = options.start_seconds.min(MAX_HLS_START_SECONDS);
        let start_seconds = if meta.duration_seconds > 0.0 {
            start_seconds.min(meta.duration_seconds)
        } else {
            start_seconds
        };

        // Start the transcode first: only a session that actually holds the
        // transcode slot publishes a stream-started event / creates a playback
        // session row — a Busy failure must not leave either behind.
        let info = self
            .start_session(
                &stream.pool(),
                item_id.clone(),
                file_path,
                restriction.as_ref(),
                HlsSessionOwner {
                    user_id: user_id.clone(),
                    library_id,
                },
                HlsSessionOptions {
                    start_seconds,
                    client_id: options.client_id,
                },
            )
            .await?;

        // If the row write fails now, end the session so a DB hiccup can't
        // hold the transcode slot for the whole idle timeout while the client
        // never learns its id.
        if let Err(e) = playback
            .start_session(
                user_id.clone(),
                item_id.clone(),
                PlaybackSessionOptions {
                    position_seconds: start_seconds,
                    duration_seconds: meta.duration_seconds,
                },
                is_admin,
                restriction.as_ref(),
            )
            .await
        {
            let _ = self.end_session(&info.session_id, &user_id, is_admin).await;
            return Err(e.into());
        }

        let _ = events
            .publish(&StreamStarted {
                user_id: user_id.clone(),
                item_id,
                position_seconds: start_seconds,
            })
            .await;

        Ok(StartedHlsSession {
            info,
            start_seconds,
            duration_seconds: meta.duration_seconds,
        })
    }

    /// Resolve the session directory for a given session ID.
    ///
    /// Returns `None` when `session_id` is not a well-formed UUID — the
    /// serving route maps that to 404. Never join raw URL input into the
    /// cache path: a `..` segment would escape the cache dir and defeat the
    /// traversal guard in the serving route.
    pub fn session_dir(&self, session_id: &str) -> Option<PathBuf> {
        hls::is_valid_session_id(session_id).then(|| self.cache_dir.join(session_id))
    }

    /// Cancel every live session owned by `user_id` with the same `client_id`
    /// — the one-live-session-per-client policy, applied before a new session
    /// starts. A stale session from the same tab (closed and re-opened
    /// quickly) must not hold the transcode slot while the new one waits;
    /// sessions from other tabs/devices are untouched.
    async fn cancel_sessions_for_client(&self, user_id: &str, client_id: Option<&str>) {
        let Some(client_id) = client_id else { return };
        let sessions = self.sessions.lock().await;
        for entry in sessions.values() {
            if entry.user_id == user_id && entry.client_id.as_deref() == Some(client_id) {
                let _ = entry.cancel.send(true);
            }
        }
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
        // Look up WITHOUT removing first: a foreign caller must not drop the
        // entry, because dropping it closes the session task's cancel channel
        // — and a closed channel re-arms the task's select as always-Ready,
        // busy-spinning a core for the rest of the transcode. The endpoint
        // still 404s so it never confirms whether the session exists.
        let Some(entry) = sessions.get(session_id) else {
            return Err(HlsServiceError::SessionNotFound(session_id.to_string()));
        };
        if !is_admin && entry.user_id != user_id.as_str() {
            return Err(HlsServiceError::SessionNotFound(session_id.to_string()));
        }
        // Observed by the session task, which kills the transcode, removes
        // the dir, and drops its permit. (The mutex is held across get and
        // remove, so the entry cannot vanish in between.)
        match sessions.remove(session_id) {
            Some(entry) => {
                let _ = entry.cancel.send(true);
                Ok(())
            }
            None => Err(HlsServiceError::SessionNotFound(session_id.to_string())),
        }
    }

    /// Whether `user_id` may serve files from the session: the session's
    /// owner or an admin, AND — for non-admins — the library grant is still
    /// in force. The serving route binds segment/playlist requests to the
    /// session's owner so a leaked session UUID alone is not a bearer
    /// credential for content the requester couldn't watch (defense in depth
    /// — content restriction is enforced at session start, and the MAR-033
    /// library grant is re-checked here on every request so a revoked grant
    /// cuts an ongoing session off immediately). Also gates the dir touch, so
    /// a foreign request can't keep a session's idle watchdog from firing.
    pub async fn session_owner(
        &self,
        pool: &sqlx::SqlitePool,
        session_id: &str,
        user_id: &UserId,
        is_admin: bool,
    ) -> bool {
        if is_admin {
            return true;
        }
        let sessions = self.sessions.lock().await;
        let Some(entry) = sessions.get(session_id) else {
            return false;
        };
        if entry.user_id != user_id.as_str() {
            return false;
        }
        // MAR-033: the grant can be revoked mid-session (admin UI) — a
        // revoked user must not keep pulling segments for the rest of the
        // transcode. The lookup is indexed and bounded per request.
        access::can_access_library(pool, false, user_id, &entry.library_id)
            .await
            .unwrap_or(false)
    }

    /// Clean up expired HLS session directories and registry entries whose
    /// session dir is already gone.
    ///
    /// Returns the number of resources cleaned up (expired dirs + purged
    /// registry entries). Called periodically by the background cleanup task
    /// in the binary crate.
    pub async fn cleanup_expired(&self) -> Result<u64, HlsServiceError> {
        let removed: u64 = hls::cleanup_expired(&self.cache_dir, self.segment_ttl)
            .await
            .map_err(HlsServiceError::Hls)?;

        // Completed sessions keep their registry entry until the cleanup task
        // removes the dir (the serving route checks ownership against the
        // entry while the dir is still servable), so purge the entries whose
        // dir is already gone in the same pass — otherwise they'd accumulate.
        let mut sessions = self.sessions.lock().await;
        let ids: Vec<String> = sessions.keys().cloned().collect();
        let mut dead = Vec::new();
        for id in &ids {
            if !tokio::fs::try_exists(self.cache_dir.join(id))
                .await
                .unwrap_or(false)
            {
                dead.push(id.clone());
            }
        }
        let purged = dead.len() as u64;
        for id in &dead {
            sessions.remove(id);
        }

        // The per-user semaphore map is deliberately NOT pruned here: entries
        // are one per user who ever streamed (bounded by the user table,
        // ~64 B each), and pruning on "all permits available" races an
        // in-flight acquire — the pending permit would land on an orphaned
        // semaphore and the user's cap could be exceeded by one.

        Ok(removed + purged)
    }
}

/// Whether a session directory's mtime is older than `idle` — the serving
/// route refreshes it on every playlist/segment request, so an mtime past
/// the threshold means no client has touched the session. A missing
/// directory (cleaned up by the background cleanup task) counts as idle so the orphaned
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
        let service = HlsService::new(cache.clone(), 3600, 1, 1);
        assert_eq!(service.cache_dir(), cache.as_path());
        assert_eq!(service.segment_ttl(), Duration::from_secs(3600));
        assert_eq!(service.max_concurrent(), 1);
        assert_eq!(service.max_per_user(), 1);
    }

    #[test]
    fn constructor_creates_a_missing_cache_dir() {
        // Regression: the AppState default passes a hardcoded `./data/hls`
        // that does not exist on a fresh container. The constructor must
        // create it before canonicalizing — otherwise the session traversal
        // guard gets a relative base and HLS requests are rejected.
        let tmp = tempfile::tempdir().expect("tempdir");
        let cache = tmp.path().join("hls"); // deliberately NOT created
        assert!(!cache.exists(), "precondition: dir missing");

        let service = HlsService::new(cache.clone(), 3600, 1, 1);

        assert!(cache.is_dir(), "constructor must create the cache dir");
        assert_eq!(service.cache_dir(), cache.canonicalize().unwrap().as_path());
    }

    #[test]
    fn service_caps_at_the_configured_concurrency() {
        let (_tmp, cache) = test_cache_dir();
        let service = HlsService::new(cache, 3600, 3, 1);
        assert_eq!(service.max_concurrent(), 3);
        assert_eq!(service.max_per_user(), 1);
    }

    #[tokio::test]
    async fn per_user_cap_limits_one_user_to_max_sessions_per_user() {
        let (_tmp, cache) = test_cache_dir();
        let service = HlsService::new(cache, 3600, 4, 1); // 4 global slots, 1 per user
        let alice = "550e8400-e29b-41d4-a716-446655440000";
        let bob = "550e8400-e29b-41d4-a716-446655440001";

        let alice_permit = service.acquire_per_user(alice).await.expect("alice 1");
        // Bob is independent of Alice's cap.
        let bob_permit = service.acquire_per_user(bob).await.expect("bob 1");

        // Alice's second request must stay blocked while she holds her slot
        // (the bounded wait would end in Busy) — one user can't hold every
        // global slot by opening many tabs/devices.
        let mut alice_second = {
            let service = service.clone();
            tokio::spawn(async move { service.acquire_per_user(alice).await })
        };
        tokio::select! {
            _ = tokio::time::sleep(std::time::Duration::from_millis(300)) => {}
            result = &mut alice_second => {
                panic!("second session acquired while the cap is held: {result:?}")
            }
        }

        // Dropping her permit frees the slot — the queued acquire (the
        // quick-reopen path) then completes.
        drop(alice_permit);
        let retry = tokio::time::timeout(std::time::Duration::from_secs(2), alice_second)
            .await
            .expect("acquire completes once the slot frees")
            .expect("no error");
        drop((bob_permit, retry));
    }

    #[tokio::test]
    async fn per_user_semaphores_survive_cleanup() {
        // Entries are one per user who ever streamed (bounded by the user
        // table) — cleanup must NOT prune them: pruning on "all permits
        // available" races an in-flight acquire and could let the per-user
        // cap be exceeded by one.
        let (_tmp, cache) = test_cache_dir();
        let service = HlsService::new(cache, 3600, 4, 2);
        let alice = "550e8400-e29b-41d4-a716-446655440000";
        {
            let _permit = service.acquire_per_user(alice).await.expect("alice");
            assert_eq!(service.per_user.lock().await.len(), 1, "entry while in use");
        }
        // Permit dropped — cleanup still keeps the entry (see above).
        service.cleanup_expired().await.expect("cleanup");
        assert_eq!(
            service.per_user.lock().await.len(),
            1,
            "per-user semaphores must survive cleanup"
        );
    }

    #[test]
    fn session_dir_resolves_correctly() {
        let (_tmp, cache) = test_cache_dir();
        let service = HlsService::new(cache.clone(), 3600, 1, 1);
        let id = uuid::Uuid::new_v4().to_string();
        assert_eq!(service.session_dir(&id), Some(cache.join(id)));
    }

    #[test]
    fn session_dir_rejects_non_uuid_segments() {
        let (_tmp, cache) = test_cache_dir();
        let service = HlsService::new(cache.clone(), 3600, 1, 1);
        // Path traversal / junk segments must never resolve to a path.
        assert_eq!(service.session_dir(".."), None);
        assert_eq!(service.session_dir("abc123"), None);
        assert_eq!(service.session_dir(""), None);
    }

    #[test]
    fn with_nvenc_selects_hardware_encoder() {
        let (_tmp, cache) = test_cache_dir();
        let service = HlsService::new(cache, 3600, 1, 1).with_nvenc();
        assert!(
            service.encoder.is_hardware(),
            "nvenc should select a hardware encoder"
        );
        assert_eq!(service.encoder.name, "h264_nvenc");
        assert_eq!(
            service.encoder.flags,
            vec!["-gpu".to_string(), "0".to_string()]
        );
    }

    #[test]
    fn default_service_uses_software_encoder() {
        let (_tmp, cache) = test_cache_dir();
        let service = HlsService::new(cache, 3600, 1, 1);
        assert!(!service.encoder.is_hardware());
        assert_eq!(service.encoder.name, "libx264");
    }

    #[tokio::test]
    async fn cleanup_returns_zero_for_empty_cache() {
        let (_tmp, cache) = test_cache_dir();
        let service = HlsService::new(cache, 1, 1, 1); // 1-second TTL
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

    fn test_library_id() -> LibraryId {
        LibraryId::parse_str("11111111-2222-4333-8444-555555555555").expect("valid library id")
    }

    async fn register_test_session(
        service: &HlsService,
        session_id: &str,
        owner: &str,
        library_id: &LibraryId,
        client_id: Option<&str>,
    ) -> watch::Receiver<bool> {
        let (tx, rx) = watch::channel(false);
        service.sessions.lock().await.insert(
            session_id.to_string(),
            SessionEntry {
                item_id: ItemId::new(),
                completed: false,
                user_id: owner.to_string(),
                library_id: library_id.clone(),
                client_id: client_id.map(str::to_string),
                cancel: tx,
            },
        );
        rx
    }

    #[tokio::test]
    async fn end_session_cancels_an_owned_session() {
        let (_tmp, cache) = test_cache_dir();
        let service = HlsService::new(cache, 3600, 1, 1);
        let session_id = uuid::Uuid::new_v4().to_string();
        let mut rx = register_test_session(
            &service,
            &session_id,
            "550e8400-e29b-41d4-a716-446655440000",
            &test_library_id(),
            Some("tab-1"),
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
        let service = HlsService::new(cache, 3600, 1, 1);
        let session_id = uuid::Uuid::new_v4().to_string();
        let rx = register_test_session(
            &service,
            &session_id,
            "550e8400-e29b-41d4-a716-446655440000",
            &test_library_id(),
            None,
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
        let service = HlsService::new(cache, 3600, 1, 1);
        let session_id = uuid::Uuid::new_v4().to_string();
        let mut rx = register_test_session(
            &service,
            &session_id,
            "550e8400-e29b-41d4-a716-446655440000",
            &test_library_id(),
            Some("tab-1"),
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
        let service = HlsService::new(cache, 3600, 1, 1);

        let err = service
            .end_session(
                &uuid::Uuid::new_v4().to_string(),
                &test_user("550e8400-e29b-41d4-a716-446655440000"),
                false,
            )
            .await
            .expect_err("unknown session must be reported not found");
        assert!(matches!(err, HlsServiceError::SessionNotFound(_)));
    }

    #[tokio::test]
    async fn end_session_by_foreign_user_leaves_the_entry_registered() {
        // Regression (F4): a foreign DELETE must NOT remove the registry
        // entry — dropping it would close the session task's cancel channel,
        // and a closed channel re-arms the task's select as always-Ready,
        // busy-spinning a core for the rest of the transcode.
        let (_tmp, cache) = test_cache_dir();
        let service = HlsService::new(cache, 3600, 1, 1);
        let session_id = uuid::Uuid::new_v4().to_string();
        let owner = "550e8400-e29b-41d4-a716-446655440000";
        let rx =
            register_test_session(&service, &session_id, owner, &test_library_id(), None).await;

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
        assert!(
            service.sessions.lock().await.contains_key(&session_id),
            "foreign DELETE must not deregister the session"
        );

        // The owner can still end it afterwards.
        service
            .end_session(&session_id, &test_user(owner), false)
            .await
            .expect("owner can still end the session");
        assert!(!service.sessions.lock().await.contains_key(&session_id));
    }

    #[tokio::test]
    async fn session_liveness_counts_only_live_transcodes() {
        // Completed sessions keep their registry entry for serving/ownership
        // checks until the TTL cleanup — but they must NOT count as active
        // playback, or the trickplay politeness gate would keep deferring
        // generation (including the just-finished item's own regeneration)
        // long after playback ended.
        let (_tmp, cache) = test_cache_dir();
        let service = HlsService::new(cache, 3600, 1, 1);
        let session_id = uuid::Uuid::new_v4().to_string();
        let item_a = ItemId::new();
        let item_b = ItemId::new();
        register_test_session(&service, &session_id, "owner", &test_library_id(), None).await;
        // Pin the registered entry's item so the assertions are deterministic.
        service
            .sessions
            .lock()
            .await
            .get_mut(&session_id)
            .unwrap()
            .item_id = item_a.clone();

        assert_eq!(service.active_sessions(), 1);
        assert!(service.is_item_active(&item_a));
        assert!(!service.is_item_active(&item_b));

        // Transcode finished (entry lingers for serving): liveness drops.
        service
            .sessions
            .lock()
            .await
            .get_mut(&session_id)
            .unwrap()
            .completed = true;
        assert_eq!(service.active_sessions(), 0);
        assert!(!service.is_item_active(&item_a));
        assert!(
            service.sessions.lock().await.contains_key(&session_id),
            "completed entries stay for serving/ownership checks"
        );
    }

    #[tokio::test]
    async fn starting_a_session_cancels_only_the_same_clients_previous_session() {
        let (_tmp, cache) = test_cache_dir();
        let service = HlsService::new(cache, 3600, 1, 1);
        let alice = "550e8400-e29b-41d4-a716-446655440000";
        let bob = "550e8400-e29b-41d4-a716-446655440001";
        let mut alice_tab1_rx = register_test_session(
            &service,
            "alice-tab1",
            alice,
            &test_library_id(),
            Some("tab-1"),
        )
        .await;
        let alice_tab2_rx = register_test_session(
            &service,
            "alice-tab2",
            alice,
            &test_library_id(),
            Some("tab-2"),
        )
        .await;
        let bob_rx =
            register_test_session(&service, "bob-tab1", bob, &test_library_id(), Some("tab-1"))
                .await;

        // A new session from Alice's tab-1 replaces her tab-1 session (the
        // quick back/forward case), so its transcode shuts down and frees the
        // slot — but other tabs and other users are untouched: they may hold
        // their own slots under a higher concurrency cap.
        service
            .cancel_sessions_for_client(alice, Some("tab-1"))
            .await;
        assert!(
            alice_tab1_rx.changed().await.is_ok(),
            "alice's tab-1 session must be cancelled"
        );
        assert!(*alice_tab1_rx.borrow());
        assert!(
            !*alice_tab2_rx.borrow(),
            "alice's other tab must stay alive"
        );
        assert!(!*bob_rx.borrow(), "bob's session must stay alive");

        // Clients without an identity never cancel anything.
        let anonymous_rx =
            register_test_session(&service, "anonymous", alice, &test_library_id(), None).await;
        service.cancel_sessions_for_client(alice, None).await;
        assert!(!*anonymous_rx.borrow(), "anonymous sessions are left alone");
    }

    #[tokio::test]
    async fn session_owner_rechecks_the_library_grant_after_revocation() {
        // MAR-033 on the serving path: a revoked grant must cut an ongoing
        // session off — the session UUID alone must not keep serving content
        // the user can no longer watch.
        let db = crate::test_support::test_db().await;
        let (_tmp, cache) = test_cache_dir();
        let service = HlsService::new(cache, 3600, 1, 1);
        let user = crate::test_support::seed_user(&db.handle, "viewer", false).await;
        let lib = crate::test_support::seed_library(
            &db.handle,
            "RevocableLib",
            crate::models::library::LibraryType::Movie,
            "",
        )
        .await;
        let session_id = uuid::Uuid::new_v4().to_string();
        let _rx =
            register_test_session(&service, &session_id, user.id.as_str(), &lib.id, None).await;

        // No grant yet → denied.
        assert!(
            !service
                .session_owner(&db.pool, &session_id, &user.id, false)
                .await,
            "no grant means no serving"
        );

        // Grant → serving allowed.
        crate::models::user_library::grant(&db.handle, user.id.clone(), lib.id.clone())
            .await
            .expect("grant");
        assert!(
            service
                .session_owner(&db.pool, &session_id, &user.id, false)
                .await,
            "granted user may serve the session"
        );

        // Revoke mid-session → serving denied again, immediately.
        crate::models::user_library::revoke(&db.handle, user.id.clone(), lib.id)
            .await
            .expect("revoke");
        assert!(
            !service
                .session_owner(&db.pool, &session_id, &user.id, false)
                .await,
            "revoked grant must cut the session off"
        );

        // Admins always serve.
        assert!(
            service
                .session_owner(&db.pool, &session_id, &user.id, true)
                .await,
            "admins bypass the grant check"
        );
    }
}
