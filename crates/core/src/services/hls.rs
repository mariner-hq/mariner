//! HLS service — adaptive bitrate session orchestration.
//!
//! One business capability: orchestrate HLS transcoding sessions — create
//! session directories, spawn per-session ffmpeg processes with the fixed
//! rendition ladder, and manage session lifecycle (cleanup).
//!
//! Reuses the shared encoder mappings for video/audio codec selection and
//! NVENC hardware-acceleration fallback.

use crate::domain::PartyId;
use crate::domain::{ItemId, LibraryId, UserId};
use crate::events::{EventBus, StreamStarted};
use crate::hardware::LadderEncoder;
use crate::hls::{self, HlsError, RenditionTier};
use crate::models::error::ModelError;
use crate::models::{media_item, technical_info};
use crate::parental::ContentRestriction;
use crate::probe;
use crate::services::access;
use crate::services::parental::assert_item_viewable;
use crate::services::party::PartyRegistry;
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

    /// Every anchor retry produced no playable video (the requested position
    /// is past the video's last frame and cannot be backed into). Surfaced as
    /// a start error rather than a dead session that would serve zero
    /// segments and stall the client at loading.
    #[error("no playable video from the requested position")]
    NoPlayableContent,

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
///
/// Replaced by the configurable `teardown_grace_seconds` (Fix D); kept as
/// the default for non-config callers.
const DEFAULT_TEARDOWN_GRACE_SECONDS: u64 = 180;

/// Sessions asked to start within this many seconds of the probed (container)
/// duration get their anchor additionally bounded by the file's real video end
/// (see the clamp in `start_playback_session`): the container duration can
/// overstate the encodable video end (a longer audio tail, muxer padding), and
/// an anchor past the video end makes ffmpeg exit with zero segments.
const NEAR_END_ANCHOR_GUARD_S: f64 = 600.0;

/// Minimum content a session anchored near the end must leave after its start
/// point (s) — the server counterpart of the web player's far-seek cap
/// (`HLS_END_RUNWAY_S`). A tail session with no runway has nothing to encode.
const END_RUNWAY_S: f64 = 1.0;

/// Pure: the effective anchor for a session start. The probed duration is the
/// CONTAINER duration, which can overstate the encodable video end (a longer
/// audio tail, muxer padding): an anchor inside the gap makes ffmpeg exit
/// immediately with ZERO segments — the session "completes" instantly and
/// every client stalls at loading (solo far-seeks and party re-mints both
/// land here; observed as skip-credits / near-end forward seeks). A start
/// within the final [`NEAR_END_ANCHOR_GUARD_S`] of the container duration is
/// therefore additionally bounded by the file's real video end minus
/// [`END_RUNWAY_S`], so the tail always has runway and plays out to `ended`.
/// A missing/absent video end falls back to the container clamp.
fn clamp_session_start(start: f64, probed_duration: f64, video_end: Option<f64>) -> f64 {
    let mut capped = start.min(probed_duration);
    if start >= probed_duration - NEAR_END_ANCHOR_GUARD_S {
        if let Some(video_end) = video_end {
            capped = capped.min((video_end - END_RUNWAY_S).max(0.0));
        }
    }
    capped
}

/// Anchor back-off step for the zero-content retry (see `start_session`): a
/// dead anchor (past the video's last frame) is pulled back by this much and
/// the session respawned until real content is produced.
const ANCHOR_BACKOFF_S: f64 = 10.0;

/// How many zero-content anchor back-offs run before the session is kept as-is
/// (an anchor at 0 producing nothing is a genuinely broken source).
const MAX_ANCHOR_BACKOFFS: u32 = 6;

/// The name of the first segment a tier playlist references through a REAL
/// (positive-duration) `#EXTINF` entry — the filename is the first non-
/// comment, non-empty line after the entry. `None` when the playlist holds
/// no real segments (a dead anchor writes at most an `#EXTINF:0` junk entry,
/// or nothing at all).
fn first_positive_segment(playlist: &str) -> Option<String> {
    let lines: Vec<&str> = playlist.lines().collect();
    for (i, line) in lines.iter().enumerate() {
        let trimmed = line.trim_start();
        if !trimmed.starts_with("#EXTINF:") {
            continue;
        }
        let positive = trimmed
            .strip_prefix("#EXTINF:")
            .and_then(|rest| rest.split(',').next())
            .and_then(|n| n.trim().parse::<f64>().ok())
            .is_some_and(|value| value > 0.01);
        if !positive {
            continue;
        }
        for next in &lines[i + 1..] {
            let next = next.trim();
            if next.is_empty() || next.starts_with('#') {
                continue;
            }
            return Some(next.to_string());
        }
    }
    None
}

/// Whether a produced media segment actually carries video packets — ffprobe
/// `-count_packets` over its video stream. A dead-zone tail session (anchor
/// past the video's last frame) can write positive-`#EXTINF` segments that
/// are AUDIO ONLY — an audio track running past the video end (observed: a
/// ~19 s audio tail on Example Title S01E01, whose container duration outlives the
/// video): the playlist says "content", but a client that never receives a
/// video frame stalls at loading forever. `Some(true)` = real video packets;
/// `Some(false)` = a video stream with zero packets, or no video stream at
/// all; `None` = ffprobe itself failed to run — the caller decides the
/// fallback.
async fn segment_has_video(ffprobe: &Path, segment: &Path) -> Option<bool> {
    // Bounded like the trickplay runner's `resolve_video_stream` probe — this
    // runs inside the slot-holding anchor retry, so an unbounded subprocess
    // would pin the single transcode slot on a stalled probe.
    let output = match tokio::time::timeout(
        std::time::Duration::from_secs(15),
        tokio::process::Command::new(ffprobe)
            .args([
                "-v",
                "error",
                "-count_packets",
                "-show_entries",
                "stream=codec_type,nb_read_packets",
                "-of",
                "csv=p=0",
            ])
            .arg(segment)
            .output(),
    )
    .await
    {
        Ok(Ok(out)) if out.status.success() => out,
        _ => return None,
    };
    let stdout = String::from_utf8_lossy(&output.stdout);
    for line in stdout.lines() {
        let Some(rest) = line.trim().strip_prefix("video,") else {
            continue;
        };
        // `nb_read_packets` prints "N/A" when the mapped video stream holds
        // zero packets (a dead anchor's empty video track) — both shapes mean
        // no playable video.
        let packets = rest.trim().parse::<u64>().unwrap_or(0);
        return Some(packets > 0);
    }
    Some(false)
}

/// Whether any rendition of the session has produced a REAL, playable
/// segment — a media playlist under a tier dir with a positive-`#EXTINF`
/// entry whose segment actually carries video packets. The anchor retry keys
/// on this: a dead anchor makes ffmpeg exit in ~0.2 s having written at most
/// an `#EXTINF:0` junk segment (or nothing at all) — or, when an audio track
/// outlives the video, positive-`#EXTINF` audio-only segments — and neither
/// may look like a healthy completed tail.
///
/// ffprobe is injectable for tests. All tiers encode the same source, so the
/// first segment that answers definitively decides; when every probe fails
/// (ffprobe hiccup, a segment raced the flush) the playlist-only verdict
/// stands, so a healthy session is never churned by a probe failure.
async fn session_has_playable_content_with_ffprobe(session_dir: &Path, ffprobe: &Path) -> bool {
    let Ok(mut tiers) = tokio::fs::read_dir(session_dir).await else {
        return false;
    };
    let mut candidates: Vec<PathBuf> = Vec::new();
    while let Ok(Some(entry)) = tiers.next_entry().await {
        if !entry.file_type().await.map(|t| t.is_dir()).unwrap_or(false) {
            continue;
        }
        let Ok(text) = tokio::fs::read_to_string(entry.path().join("playlist.m3u8")).await else {
            continue;
        };
        if let Some(file) = first_positive_segment(&text) {
            candidates.push(entry.path().join(file));
        }
    }
    if candidates.is_empty() {
        return false; // no real segments anywhere — the dead-anchor junk shape
    }
    for segment in &candidates {
        if let Some(has_video) = segment_has_video(ffprobe, segment).await {
            return has_video;
        }
    }
    // Candidates existed but every probe failed — trust the playlist, as
    // before the video check existed.
    true
}

/// [`session_has_playable_content_with_ffprobe`] with ffprobe from `PATH`.
async fn session_has_playable_content(session_dir: &Path) -> bool {
    session_has_playable_content_with_ffprobe(session_dir, Path::new(probe::FFPROBE)).await
}

/// How long a paused player may go without a segment request before the
/// transcode is suspended (SIGSTOP, Fix A). Default matches the config
/// default; the pause watchdog (WI-2) consumes it.
const DEFAULT_PAUSE_GRACE_SECONDS: u64 = 20;

/// Source audio codecs the ladder copies instead of re-encoding to AAC
/// (WI-6 / MAR-127) — mirrors the config default (EMPTY by default since
/// Issue 12: ac3/eac3 passthrough is unplayable on desktop Chrome, so the
/// feature stays off unless the deploy explicitly whitelists codecs for
/// Safari/TV clients).
fn default_hls_audio_passthrough_codecs() -> Vec<String> {
    Vec::new()
}

/// How long `start_session` waits for ffmpeg to write `master.m3u8` before
/// returning the session (Issue 14). The client polls the master immediately
/// after `/hls` responds; without this wait the first 1-3 requests 404 (the
/// playlist appears only after the first segment lands, ~200-500 ms on the
/// NAS). Bounded so a pathological first segment never blocks the response
/// forever — the client's manifest retry covers the rare miss.
const MASTER_PLAYLIST_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

/// Poll interval while waiting for `master.m3u8`.
const MASTER_PLAYLIST_POLL: std::time::Duration = std::time::Duration::from_millis(100);

/// How often the session-lifetime task checks the dir mtime for idleness.
const IDLE_CHECK_INTERVAL: std::time::Duration = std::time::Duration::from_secs(30);

/// How often the pause watchdog checks whether the transcode should be
/// suspended (SIGSTOP). Finer than the idle check on purpose: a 20 s pause
/// grace needs a ~5 s tick, and the 30 s idle tick would detect it too late.
const PAUSE_CHECK_INTERVAL: std::time::Duration = std::time::Duration::from_secs(5);

/// How long a session request waits for the single transcode slot before
/// failing with [`HlsServiceError::Busy`] — a bounded wait beats an
/// unbounded one when another session is actively playing.
const SESSION_SLOT_WAIT: std::time::Duration = std::time::Duration::from_secs(15);

/// How often a live session's MAR-033 library grant is re-checked against
/// the DB. The re-check stays (revocation must cut an ongoing session off),
/// but the indexed roundtrip — the only DB touch on the hottest serving
/// path — runs at most once per window per session instead of once per
/// segment/playlist request (~1–2 reads/s) (sonic M6).
const GRANT_RECHECK_INTERVAL: std::time::Duration = std::time::Duration::from_secs(30);

/// How long a suspended session waits to re-acquire the transcode slot on
/// resume (M5). Bounded per pause tick so the loop stays responsive to
/// cancel/idle; the next tick retries while the client's fragment loader
/// does the same.
const RESUME_SLOT_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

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
    /// The party this session serves, when party-owned (MAR-049). Party
    /// presence supersedes the idle watchdog for the session's WHOLE life
    /// (live and completed — the room stays alive through the completed tail
    /// and teardown ends the session explicitly) and the serving gate accepts
    /// any current participant instead of a single owner.
    party_id: Option<PartyId>,
    /// Set to `true` to ask the session task to kill the transcode.
    cancel: watch::Sender<bool>,
    /// The transcode's OS pid — the pause watchdog SIGSTOPs it, the serving
    /// route SIGCONTs it on the next `.ts` request. `None` once the transcode
    /// has finished (Fix A / WI-2).
    transcode_pid: Option<u32>,
    /// Whether the transcode is currently suspended (SIGSTOPped). The pause
    /// watchdog sets it; the session task clears it on resume. While
    /// suspended, the transcode slot is RELEASED (M5) — a paused tab can't
    /// pin the single global slot — and re-acquired before the transcode is
    /// resumed (SIGCONT) on the next `.ts` request.
    paused: bool,
    /// When the last `.ts` segment was requested — the pause watchdog's
    /// clock. Playlist polls never touch it, so a paused hls.js client
    /// (which keeps polling playlists) still gets suspended.
    last_segment_request: std::time::Instant,
    /// When the MAR-033 library grant was last re-checked per REQUESTING USER
    /// (sonic M6 — the serving route throttles the per-request DB roundtrip to
    /// this window). Keyed by user id because the re-check is per-user: a solo
    /// session has one key (its owner); a party-owned session has one key per
    /// participant, so one member's fresh check can never mask another's
    /// revoked grant for the rest of the window. Empty = stale — the FIRST
    /// request always performs a real check (a session must not serve on a
    /// cached grant it never verified).
    last_grant_check: HashMap<String, std::time::Instant>,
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
    /// Marks the session party-owned (MAR-049): `PartyService` mints with
    /// this set. The HTTP route never sets it. Effect: the idle watchdog is
    /// superseded by party presence while the party is live, and the serving
    /// gate accepts any current party participant.
    pub party_id: Option<PartyId>,
    /// Key for the per-user transcode permit. `None` = the owner's user id
    /// (solo semantics). Parties pass a party-scoped key so a party session
    /// never consumes the starter's per-user cap — a room's stream is the
    /// room's, not the starter's (plan §6.5).
    pub per_user_permit_key: Option<String>,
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
    encoder: LadderEncoder,
    /// How long a paused player may go without a segment request before the
    /// transcode is suspended (SIGSTOP, Fix A). Config `hls.pause_grace_seconds`.
    pause_grace: Duration,
    /// How long a session (live or completed) may go without any request
    /// before its transcode is killed and the session dir removed (Fix D).
    /// Config `hls.teardown_grace_seconds`; replaces the old hardcoded
    /// `IDLE_SESSION_TIMEOUT`.
    teardown_grace: Duration,
    /// Sessions by id — `end_session` cancels a specific transcode, and
    /// each session task deregisters itself when it exits. Completed sessions
    /// keep their entry for serving/ownership checks until the TTL cleanup;
    /// `active_sessions()`/`is_item_active()` count only live (non-completed)
    /// entries.
    sessions: Arc<Mutex<HashMap<String, SessionEntry>>>,
    /// Party rooms (MAR-049). `None` (default, tests/embedded) keeps today's
    /// single-owner semantics byte-for-byte; the binary wires the shared
    /// registry so party-owned sessions can resolve participant membership at
    /// serve time without a core-service cycle.
    party_registry: Option<PartyRegistry>,
    /// Source audio codecs whose bitstream the ladder copies instead of
    /// re-encoding to AAC (`-c:a copy`, WI-6 / MAR-127). Config
    /// `hls.audio_passthrough_codecs`; EMPTY by default since Issue 12 —
    /// ac3/eac3 passthrough is unplayable on desktop Chrome (MSE has no
    /// AC-3), so the feature is opt-in for clients that can carry it.
    audio_passthrough_codecs: Vec<String>,
    /// Whether AV1 sources may run the full-GPU ladder — false when the boot
    /// per-codec decode probe proved the device can't hw-decode AV1 (e.g. the
    /// NAS's VCN-2): those sources start on the CPU chain instead of paying a
    /// guaranteed `scale_vaapi` startup failure + fallback (Issue 19
    /// follow-up). Defaults true so non-wired callers keep the static
    /// allowlist behavior.
    av1_gpu_ladder: bool,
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
            encoder: LadderEncoder::software(),
            pause_grace: Duration::from_secs(DEFAULT_PAUSE_GRACE_SECONDS),
            teardown_grace: Duration::from_secs(DEFAULT_TEARDOWN_GRACE_SECONDS),
            sessions: Arc::new(Mutex::new(HashMap::new())),
            party_registry: None,
            audio_passthrough_codecs: default_hls_audio_passthrough_codecs(),
            av1_gpu_ladder: true,
        }
    }

    /// Set whether AV1 sources may use the full-GPU ladder (Issue 19
    /// follow-up). The binary passes the boot per-codec decode probe's verdict
    /// (`hardware::probe_codec_decode(..., "av1")`); the constructor defaults
    /// to true (static-allowlist behavior) for non-wired callers.
    pub fn with_av1_gpu_ladder(mut self, on: bool) -> Self {
        self.av1_gpu_ladder = on;
        self
    }

    /// Set the source audio codecs whose bitstream the ladder copies instead
    /// of re-encoding to AAC (WI-6 / MAR-127). Config
    /// `hls.audio_passthrough_codecs` — call with the resolved config; the
    /// constructor defaults to empty (Issue 12: Chrome can't play ac3/eac3 in
    /// MSE, so passthrough is opt-in for Safari/TV clients).
    pub fn with_audio_passthrough(mut self, codecs: Vec<String>) -> Self {
        self.audio_passthrough_codecs = codecs;
        self
    }

    /// Override the grace periods (Fix A pause watchdog + Fix D completed-
    /// session teardown) with the configured `[hls]` values. Defaults match
    /// the config defaults (20 s / 180 s) — call with the resolved config.
    pub fn with_grace_periods(
        mut self,
        pause_grace_seconds: u64,
        teardown_grace_seconds: u64,
    ) -> Self {
        self.pause_grace = Duration::from_secs(pause_grace_seconds);
        self.teardown_grace = Duration::from_secs(teardown_grace_seconds);
        self
    }

    /// Attach the shared party registry (MAR-049): party-owned sessions
    /// resolve participant membership through it at serve time. `None`
    /// (default) keeps the single-owner serving gate unchanged.
    pub fn with_party_registry(mut self, registry: PartyRegistry) -> Self {
        self.party_registry = Some(registry);
        self
    }

    /// Enable/disable the full-GPU ladder (Fix F / WI-3): VAAPI sessions keep
    /// frames on the GPU end-to-end (`scale_vaapi`, no download → CPU scale →
    /// `hwupload` round-trip). Only takes effect for the VAAPI mechanism; a
    /// GPU-ladder session that fails at startup falls back to the CPU chain,
    /// then software. Config `hls.full_gpu_ladder`.
    pub fn with_gpu_ladder(mut self, on: bool) -> Self {
        self.encoder = self.encoder.with_gpu_ladder(on);
        self
    }

    /// Select the video encoder for the HLS ladder from a resolved hardware
    /// profile (called after startup detection).
    pub fn with_encoder(mut self, encoder: LadderEncoder) -> Self {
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
        permit_key: &str,
    ) -> Result<OwnedSemaphorePermit, HlsServiceError> {
        let semaphore = self.per_user_semaphore(permit_key).await;
        tokio::time::timeout(SESSION_SLOT_WAIT, semaphore.acquire_owned())
            .await
            .map_err(|_| HlsServiceError::Busy)?
            .map_err(|_| HlsError::SpawnError("HLS per-user semaphore closed".into()).into())
    }

    /// The per-user semaphore for `permit_key` (created on first use; one
    /// entry per key, bounded by the user table plus one entry per active
    /// party). Exposed for the session task, which re-acquires it when a
    /// suspended session resumes (M5). Solo sessions key on the user id;
    /// party sessions on a party-scoped key (plan §6.5).
    async fn per_user_semaphore(&self, permit_key: &str) -> Arc<Semaphore> {
        let mut map = self.per_user.lock().await;
        map.entry(permit_key.to_string())
            .or_insert_with(|| Arc::new(Semaphore::new(self.max_per_user)))
            .clone()
    }

    /// Drop the per-user transcode-permit entry a party's sessions held.
    /// Party rooms churn but the permit map otherwise never prunes (see
    /// `cleanup_expired`), so a party entry would outlive its room forever —
    /// solo entries are bounded by the user table, party entries by nothing.
    /// `PartyService::teardown` calls this under the room's session-op lock
    /// with no re-mint to follow, so no acquire for the key can be in flight
    /// (the prune-race `cleanup_expired` documents); a suspended session's
    /// task may still be releasing its permit on the orphaned semaphore,
    /// which is harmless — the permit holds its own `Arc`.
    pub async fn prune_party_permit(&self, party_id: &PartyId) {
        let mut map = self.per_user.lock().await;
        map.remove(&party_permit_key(party_id));
    }

    /// Start an HLS transcoding session for a media item.
    ///
    /// 1. Fetches technical info to determine source resolution and codecs.
    /// 2. Filters the rendition ladder to active tiers (capped at source height).
    /// 3. Resolves the video encoder (NVENC if available and compatible, else software).
    /// 4. Creates the session directory and spawns ffmpeg.
    ///
    /// Returns the [`HlsSessionInfo`] and the EFFECTIVE start offset (the
    /// requested start, possibly backed off when the anchor was past the
    /// video's last frame — see the anchor-retry comment in the body) —
    /// ffmpeg runs in the background. The caller should NOT await the handle;
    /// it is stored in-memory for cleanup/lifecycle management. A
    /// `restriction` rejects restricted items (defense in depth — the
    /// streaming handler already checks via `resolve_metadata`). `options`
    /// carries the start position and the client identity (see
    /// [`HlsSessionOptions`]).
    pub async fn start_session(
        &self,
        pool: &sqlx::SqlitePool,
        item_id: ItemId,
        file_path: &Path,
        restriction: Option<&ContentRestriction>,
        owner: HlsSessionOwner,
        options: HlsSessionOptions,
    ) -> Result<(HlsSessionInfo, f64), HlsServiceError> {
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
        let mut encoder = self.encoder.clone();
        // Issue 19 (+ follow-up): resolve the effective ladder shape for the
        // source codec — GPU ladder only for VAAPI-decodable codecs (AV1 only
        // when the device hw-decodes it), and AV1 on a device that can't
        // hw-decode it drops decode hwaccel entirely (see
        // [`hls::resolve_session_encoder`]). Pure — extracted for unit tests.
        let codec = tech_info.as_ref().and_then(|t| t.video_codec.as_deref());
        encoder = hls::resolve_session_encoder(encoder, codec, self.av1_gpu_ladder);

        // Audio: AAC re-encode by default (required for wide HLS compatibility)
        // — or bitstream passthrough (`-c:a copy`, WI-6 / MAR-127) when the
        // source's primary audio codec is in the configured whitelist (empty
        // by default since Issue 12 — Chrome can't play ac3/eac3 in TS MSE).
        let audio_enc = audio_encoder_for("aac")
            .ok_or_else(|| HlsServiceError::UnsupportedEncoder("aac".into()))?;
        let audio_mode = hls::audio_mode_for(
            tech_info.as_ref().and_then(|t| t.audio_codec.as_deref()),
            &self.audio_passthrough_codecs,
            audio_enc,
        );
        // Issue 20: ADTS can't carry >7-channel configurations (Atmos
        // 5.1.2/7.1.4) — the re-encode caps at 6ch (5.1) so the session
        // starts instead of dying at "channelConfiguration > 7 is not
        // supported in ADTS".
        let audio_channels = tech_info.as_ref().and_then(|t| t.audio_channels);

        // A new session replaces the same client's previous session (quick
        // back/forward navigation re-opens the same tab) before waiting for
        // the slot, so the old transcode shuts down and drops its permit
        // while this request waits — the wait succeeds in milliseconds
        // instead of timing out with Busy. Other tabs/devices (different
        // client ids) are left alone: they hold their own slots.
        self.cancel_sessions_for_client(
            owner.user_id.as_str(),
            options.client_id.as_deref(),
            options.party_id.as_ref(),
        )
        .await;

        // Per-user cap first (the stricter limit): the same-client session
        // was just cancelled, so its permit frees within the wait window — the
        // quick-reopen path behaves exactly like the global slot wait.
        // Party sessions key the permit on the party (not the starter), so a
        // room's stream never consumes a member's personal cap (plan §6.5).
        let permit_key = options
            .per_user_permit_key
            .clone()
            .unwrap_or_else(|| owner.user_id.as_str().to_string());
        let user_permit = self.acquire_per_user(&permit_key).await?;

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

        // A hardware ladder can fail at process start even when startup
        // detection listed it (GPU/driver mismatch inside a container, or a
        // GPU-ladder graph the driver refuses). Give each stage a short grace
        // period and retry down the chain — GPU ladder (`scale_vaapi`) → CPU
        // chain (same encoder, auto-download decode) → software — in a fresh
        // session dir so the client's session stays valid. Pure-software
        // sessions have an empty chain and skip the loop entirely.
        //
        // Not every fast exit is a failure: a session re-anchored near the
        // content's end (skip-credits-to-EOF, scrub to the last seconds)
        // legitimately encodes its short tail and exits 0 within the grace.
        // Falling back on that would kill a perfectly good session and churn
        // the whole chain — each attempt re-encoding the tail — the
        // endless-loading reports (v1 retest 2026-09-02/03; observed in the
        // wild as exit_code 0 "failed at startup" twice in a row). Only a
        // genuine startup failure falls back: a non-zero exit, or a clean
        // exit that never wrote the master playlist (nothing was encoded).
        //
        // Above the encoder chain sits an ANCHOR retry: the probed duration is
        // the CONTAINER duration, which can overstate the playable length — an
        // audio track running seconds past the video (observed: a ~19 s audio
        // tail on an episode whose video ended 19 s earlier, the video track
        // carrying NO duration metadata at all). A session anchored inside
        // that dead zone makes ffmpeg seek past the last video frame and exit
        // in ~0.2 s having produced no real content (at most an `#EXTINF:0`
        // junk segment — or, on some ffmpeg builds, positive-`#EXTINF`
        // AUDIO-ONLY segments from the surviving audio tail), "completing"
        // instantly and stalling every client at loading — the skip-credits /
        // near-end seek reports. Such an anchor is backed off and the session
        // respawned until a segment with real video is produced (or the
        // anchor reaches 0 / the retries are exhausted).
        let mut effective_start = options.start_seconds;
        let mut anchor_backoffs_left = MAX_ANCHOR_BACKOFFS;
        let mut active_encoder = encoder.clone();
        let mut fell_back_to_software = false;
        let mut handle = loop {
            // Fresh binding per iteration (the outer `handle` is declared by
            // this very loop, so the body must shadow it rather than assign).
            let mut handle = hls::start_hls_transcode(
                file_path,
                &session_dir,
                &tiers,
                &active_encoder,
                audio_mode,
                effective_start,
                audio_channels,
            )
            .await?;

            let fallbacks = hls::session_fallbacks(&active_encoder, codec, sw_video_enc);
            for next in fallbacks {
                let early = hls::exited_early(&mut handle, HW_STARTUP_GRACE)
                    .await
                    .map_err(|e| HlsServiceError::Hls(hls::HlsError::IoError(e.to_string())))?;
                if !early {
                    break; // the current stage is healthy — done
                }
                let exit_code = handle.try_wait().ok().flatten();
                let exit_success = exit_code.is_some_and(|s| s.success());
                // Only a NON-ZERO fast exit cascades the ladder (a real
                // startup failure — see [`hls::should_fallback_on_fast_exit`]).
                // A CLEAN fast exit never does: a success WITH a master is a
                // completed tail (keep), and a success WITHOUT one is the
                // dead-anchor shape — the transcode had nothing to encode and
                // exited in ~0.2 s — which is an anchor/source property, owned
                // by the anchor check below. Cascading those respawns every
                // fallback stage at the same dead anchor and strands the
                // session on the LAST fallback (software) once the anchor
                // backs off into real content.
                if !hls::should_fallback_on_fast_exit(exit_success) {
                    if tokio::fs::try_exists(session_dir.join("master.m3u8"))
                        .await
                        .unwrap_or(false)
                    {
                        tracing::info!(
                            session_id = %session_id,
                            exit_code = ?exit_code,
                            "HLS transcode completed within the startup grace (tail-anchored session); keeping it"
                        );
                    }
                    break;
                }
                let stderr = handle
                    .stderr_tail_settled(std::time::Duration::from_secs(2))
                    .await;
                tracing::warn!(
                    session_id = %session_id,
                    exit_code = ?exit_code,
                    stderr = %stderr,
                    fallback = next.name,
                    "HLS ladder stage failed at startup; retrying with fallback"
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
                    &next,
                    audio_mode,
                    effective_start,
                    audio_channels,
                )
                .await?;
                active_encoder = next;
                if active_encoder.name == sw_video_enc {
                    fell_back_to_software = true;
                }
            }

            // Issue 14: don't hand the client a session whose master playlist
            // isn't written yet — the first 1-3 `master.m3u8` polls 404'd (the
            // playlist appears only after the first segment lands). Wait a
            // bounded grace for it; the client's manifest retry covers a
            // pathological slow first segment. Only a STILL-RUNNING process
            // can still write it — an exited one (dead anchor, completed
            // tail, exhausted ladder) never will, so the wait is skipped for
            // it instead of burning the slot for a master that cannot come.
            if handle.try_wait().ok().flatten().is_none() {
                let master_path = session_dir.join("master.m3u8");
                let master_deadline = std::time::Instant::now() + MASTER_PLAYLIST_WAIT;
                while std::time::Instant::now() < master_deadline {
                    if tokio::fs::try_exists(&master_path).await.unwrap_or(false) {
                        break;
                    }
                    tokio::time::sleep(MASTER_PLAYLIST_POLL).await;
                }
                if !tokio::fs::try_exists(&master_path).await.unwrap_or(false) {
                    // Pathological first segment — the client's manifest retry
                    // covers it, but make it diagnosable in the logs.
                    tracing::debug!(
                        session_id = %session_id,
                        "master.m3u8 not written within the startup grace — the client's manifest retry covers it"
                    );
                }
            }

            // Anchor sanity: the transcode died within the startup window and
            // produced no real content — the anchor was past the video's last
            // frame (see the anchor-retry comment above). Back the anchor off
            // and respawn; a still-running or content-producing session is
            // healthy and returned as-is.
            let exited = handle.try_wait().ok().flatten();
            if exited.is_some() && !session_has_playable_content(&session_dir).await {
                if effective_start > 0.0 && anchor_backoffs_left > 0 {
                    tracing::warn!(
                        session_id = %session_id,
                        start_seconds = effective_start,
                        "HLS session produced no content (anchored past the end of the video); backing off and retrying"
                    );
                    drop(handle); // kills the child and releases the session dir
                    if let Err(e) = tokio::fs::remove_dir_all(&session_dir).await {
                        tracing::warn!(
                            session_id = %session_id,
                            error = %e,
                            "failed to clean up empty HLS session dir"
                        );
                    }
                    session_dir = hls::create_session_dir(&self.cache_dir).await?;
                    session_id = session_dir
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("unknown")
                        .to_string();
                    effective_start = (effective_start - ANCHOR_BACKOFF_S).max(0.0);
                    anchor_backoffs_left -= 1;
                    // A dead anchor is a POSITION problem, not an encoder
                    // problem: the retry starts from the configured mechanism
                    // again (a fallback cascade above must not permanently
                    // strand the session on software just because the first
                    // attempt anchored past the video's last frame).
                    active_encoder = encoder.clone();
                    fell_back_to_software = false;
                    continue;
                }
                // Exhausted (anchor at 0, or every backoff spent) — a dead
                // session must never reach the client: it would serve zero
                // segments and stall every player at loading, the original
                // near-end bug. Surface a start error instead (the client's
                // far-seek cap / retry handles it).
                tracing::warn!(
                    session_id = %session_id,
                    start_seconds = effective_start,
                    "HLS session produced no content at anchor 0 / after retries — the source is unplayable from this position"
                );
                drop(handle); // kills the child
                if let Err(e) = tokio::fs::remove_dir_all(&session_dir).await {
                    tracing::warn!(
                        session_id = %session_id,
                        error = %e,
                        "failed to clean up empty HLS session dir"
                    );
                }
                return Err(HlsServiceError::NoPlayableContent);
            }
            break handle;
        };

        // Effective decode mode for this session — the per-session confirmation
        // that hardware decode is in play (or that a startup failure dropped
        // the whole session to software). The boot log's "HLS hardware decode
        // available" gates the pipeline; this line proves the running session
        // actually uses it.
        let (session_encoder, session_hwdecode) = if fell_back_to_software {
            (sw_video_enc, false)
        } else {
            (active_encoder.name, active_encoder.hw_decode_enabled())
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
        let transcode_pid = handle.pid();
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
                    party_id: options.party_id,
                    cancel: cancel_tx,
                    transcode_pid,
                    paused: false,
                    last_segment_request: std::time::Instant::now(),
                    last_grant_check: HashMap::new(),
                },
            );
        }
        let sessions_registry = self.sessions.clone();
        // The source path is read by the transcode; the cleanup task drops its
        // pages at session end (the spawn closure below is `move`).
        let bg_file_path = file_path.to_path_buf();
        let teardown_grace = self.teardown_grace;
        let pause_grace = self.pause_grace;
        // M5: the task re-acquires the slot when a suspended session resumes
        // — capture the semaphores here (the per-user one is the same Arc
        // `acquire_per_user` resolved, so the cap is shared).
        let global_sem = self.semaphore.clone();
        let per_user_sem = self.per_user_semaphore(&permit_key).await;
        // MAR-049: the resume arm consults the party registry so a party-
        // owned session only wakes its transcode while the room is playing.
        let party_registry = self.party_registry.clone();

        tokio::spawn(async move {
            // The transcode slot lives HERE, not in `start_session`, so
            // concurrent sessions are actually capped at MAX_CONCURRENT_HLS
            // (global) and at `max_sessions_per_user` (per user). It is
            // released when the transcode ends or the watchdog kills the
            // session — AND while the transcode is suspended (M5): a paused
            // tab must not pin the single global slot, so the pause arm
            // drops the permits and the resume arm re-acquires them before
            // SIGCONT.
            let mut user_permit = Some(user_permit);
            let mut permit = Some(permit);
            let mut cancel_rx = Some(cancel_rx);

            let mut idle_check = tokio::time::interval(IDLE_CHECK_INTERVAL);
            idle_check.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            let mut pause_check = tokio::time::interval(PAUSE_CHECK_INTERVAL);
            pause_check.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            // Fix D: the task outlives the transcode. `transcode_outcome`
            // records the exit the first time `wait` returns, then the loop
            // keeps ticking the idle check so a COMPLETED session's dir is
            // reaped after `teardown_grace` instead of lingering until the
            // TTL cleanup. The loop only exits via a watchdog abort
            // (idle/cancelled).
            let mut transcode_outcome: Option<std::io::Result<std::process::ExitStatus>> = None;
            let abort = loop {
                let cancelled = tokio::select! {
                    status = async {
                        match transcode_outcome {
                            Some(_) => std::future::pending().await,
                            None => handle.wait().await,
                        }
                    } => {
                        match &status {
                            Ok(ok) if ok.success() => {
                                tracing::info!(
                                    session_id = %bg_session_id,
                                    "HLS transcode completed successfully"
                                );
                            }
                            Ok(status) => {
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
                            Err(e) => {
                                tracing::error!(
                                    session_id = %bg_session_id,
                                    error = %e,
                                    "HLS transcode process error"
                                );
                            }
                        }
                        transcode_outcome = Some(status);
                        // Playback is over — stop counting the session as
                        // active (trickplay politeness gate) while the task
                        // lingers for teardown, and clear the pause watchdog's
                        // pid (the process is gone).
                        if let Some(entry) =
                            sessions_registry.lock().await.get_mut(&bg_session_id)
                        {
                            entry.completed = true;
                            entry.transcode_pid = None;
                        }
                        // The transcode is done — nothing will ever encode for
                        // this session again (a seek beyond its window starts a
                        // NEW session), so release the slot now instead of
                        // pinning it until the idle reap. Solo clients DELETE
                        // the session at end-of-play anyway; party sessions
                        // never DELETE, so this drop is what frees the slot the
                        // moment a party's item completes — its dir keeps
                        // serving the buffered tail from disk (MAR-049).
                        drop(user_permit.take());
                        drop(permit.take());
                        continue;
                    }
                    _ = idle_check.tick() => {
                        // Party-owned sessions are kept alive by party
                        // presence, not raw request activity, for their WHOLE
                        // life (live AND completed): a long pause with
                        // buffered players generates no requests, and must not
                        // kill a room whose seats are still connected
                        // (MAR-049). Under 1S the room stays alive through the
                        // completed tail (members keep control + serving from
                        // disk), so only a room that no longer exists may be
                        // reaped — teardown normally ends the session in the
                        // same step as the room, so this arm is the backstop
                        // for rooms gone without an explicit end.
                        let party_id = {
                            let sessions = sessions_registry.lock().await;
                            sessions.get(&bg_session_id).and_then(|e| e.party_id.clone())
                        };
                        let room_alive = match (&party_registry, &party_id) {
                            (Some(registry), Some(pid)) => registry.room_exists(pid).await,
                            _ => false,
                        };
                        if !room_alive && session_dir_idle(&bg_session_dir, teardown_grace).await
                        {
                            break Abort::Idle;
                        }
                        continue;
                    }
                    _ = pause_check.tick() => {
                        if maybe_pause_transcode(&sessions_registry, &bg_session_id, pause_grace)
                            .await
                        {
                            // M5: just suspended — release the slot so a
                            // paused tab can't pin it (forty-five-fc Medium).
                            // Re-acquired below when the client resumes.
                            drop(user_permit.take());
                            drop(permit.take());
                            tracing::info!(
                                session_id = %bg_session_id,
                                "HLS transcode slot released while suspended"
                            );
                            continue;
                        }
                        // Resume: a suspended session whose client is
                        // requesting segments again must re-acquire the slot
                        // BEFORE SIGCONT, so a running transcode always holds
                        // a permit. Bounded per tick (the next tick retries
                        // while the client's fragment loader does the same).
                        // For a party-owned session the room's timeline also
                        // has to be playing — see `party_resume_allowed`.
                        if permit.is_none()
                            && session_wants_resume(
                                &sessions_registry,
                                &bg_session_id,
                                pause_grace,
                            )
                            .await
                            && party_resume_allowed(
                                party_room_playing(
                                    &party_registry,
                                    &sessions_registry,
                                    &bg_session_id,
                                )
                                .await,
                            )
                        {
                            if let Some((up, gp)) = resume_suspended_transcode(
                                &sessions_registry,
                                &bg_session_id,
                                &global_sem,
                                &per_user_sem,
                            )
                            .await
                            {
                                user_permit = Some(up);
                                permit = Some(gp);
                            }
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
                    break Abort::Cancelled;
                }
            };

            // Every exit path is a teardown: kill the (possibly already
            // finished) transcode, drop the segment page cache, remove the
            // dir, and deregister. Completed sessions keep their entry only
            // while the dir is servable — once it's gone, ownership checks
            // are moot.
            match abort {
                Abort::Idle => {
                    tracing::info!(
                        session_id = %bg_session_id,
                        idle_timeout_s = teardown_grace.as_secs(),
                        "HLS session idle; tearing down"
                    );
                }
                Abort::Cancelled => {
                    tracing::info!(
                        session_id = %bg_session_id,
                        "HLS session ended by client; tearing down"
                    );
                }
            }
            drop(handle); // Drop kills the child process (no-op if already exited).
                          // Fix B: evict the segment files' pages BEFORE unlink so the
                          // container's counted memory drops immediately (the pages were
                          // reclaimable but nothing was dropping them).
            crate::util::drop_dir_page_cache(&bg_session_dir).await;
            if let Err(e) = tokio::fs::remove_dir_all(&bg_session_dir).await {
                if e.kind() != std::io::ErrorKind::NotFound {
                    tracing::warn!(
                        session_id = %bg_session_id,
                        error = %e,
                        "failed to clean up HLS session dir"
                    );
                }
            }
            // The transcode read the whole source (or a long prefix); evict
            // its pages from the cgroup's file cache so an evening of
            // playback doesn't leave multi-GB of reclaimable-but-counted
            // memory behind (same rationale as the probe/trickplay drops).
            crate::util::drop_file_page_cache(&bg_file_path);
            sessions_registry.lock().await.remove(&bg_session_id);
        });

        let master_playlist_path = session_dir.join("master.m3u8");

        Ok((
            HlsSessionInfo {
                session_id,
                session_dir,
                master_playlist_path,
                tiers,
            },
            effective_start,
        ))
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
        // a multi-hundred-character `-ss` argument. Near-end anchors are
        // additionally bounded by the file's real video end (see
        // [`clamp_session_start`]).
        const MAX_HLS_START_SECONDS: f64 = 10.0 * 365.25 * 24.0 * 3600.0;
        let start_seconds = options.start_seconds.min(MAX_HLS_START_SECONDS);
        let start_seconds = if meta.duration_seconds > 0.0 {
            let video_end = if start_seconds >= meta.duration_seconds - NEAR_END_ANCHOR_GUARD_S {
                probe::video_stream_duration(file_path).await
            } else {
                None
            };
            clamp_session_start(start_seconds, meta.duration_seconds, video_end)
        } else {
            start_seconds
        };

        // Start the transcode first: only a session that actually holds the
        // transcode slot publishes a stream-started event / creates a playback
        // session row — a Busy failure must not leave either behind.
        let (info, actual_start_seconds) = self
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
                    party_id: options.party_id,
                    per_user_permit_key: options.per_user_permit_key,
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
                    // The EFFECTIVE anchor (the requested start, backed off when
                    // the request landed past the video's end) — playback rows
                    // and the response must agree with where the transcode
                    // actually began.
                    position_seconds: actual_start_seconds,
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
                position_seconds: actual_start_seconds,
            })
            .await;

        Ok(StartedHlsSession {
            info,
            start_seconds: actual_start_seconds,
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
    async fn cancel_sessions_for_client(
        &self,
        user_id: &str,
        client_id: Option<&str>,
        party_id: Option<&PartyId>,
    ) {
        let Some(client_id) = client_id else { return };
        let sessions = self.sessions.lock().await;
        for entry in sessions.values() {
            // Same-client replacement is scoped to the same session KIND: a
            // party re-mint replaces only the same party's session, and a
            // solo start NEVER cancels a party-owned session (gauntlet M2 —
            // without the kind filter, a departed starter could forge
            // `party:{id}` as a solo client id and kill the shared session).
            if entry.user_id == user_id
                && entry.client_id.as_deref() == Some(client_id)
                && entry.party_id.as_ref() == party_id
            {
                let _ = entry.cancel.send(true);
            }
        }
    }

    /// Whether `user_id` may END `session_id` through the external endpoint
    /// (gauntlet M2): an admin always may; a party-owned session belongs to
    /// the room's CURRENT members, so a member who left (or lost their
    /// grant) keeps no kill switch — the same membership rule the serving
    /// gate applies. Solo sessions return `true` here and keep the stricter
    /// owner-only rule inside [`Self::end_session`]. The room's own flows
    /// (teardown, re-mints) end party sessions internally and never call
    /// this gate.
    pub async fn can_end_session(
        &self,
        session_id: &str,
        user_id: &UserId,
        is_admin: bool,
    ) -> bool {
        if is_admin {
            return true;
        }
        let party_id = {
            let sessions = self.sessions.lock().await;
            sessions.get(session_id).and_then(|e| e.party_id.clone())
        };
        let Some(party_id) = party_id else {
            return true; // solo — end_session's owner check applies
        };
        let Some(registry) = &self.party_registry else {
            return false; // party-owned session without a registry: deny
        };
        registry.contains_participant(&party_id, user_id).await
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
        {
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
            let _ = entry.cancel.send(true);
            sessions.remove(session_id);
        } // Mutex released before fs IO — never held across the directory work.

        // Fix E: remove the session dir here — teardown must not be delegated
        // to the session task (which may have already exited, or be about to
        // win the race). A missing dir means the task's own teardown already
        // removed it.
        if let Some(dir) = self.session_dir(session_id) {
            crate::util::drop_dir_page_cache(&dir).await;
            if let Err(e) = tokio::fs::remove_dir_all(&dir).await {
                if e.kind() != std::io::ErrorKind::NotFound {
                    tracing::warn!(
                        session_id = %session_id,
                        error = %e,
                        "failed to remove HLS session dir on end"
                    );
                }
            }
        }
        Ok(())
    }

    /// Whether `user_id` may serve files from the session: the session's
    /// owner or an admin — or, for party-owned sessions, any current party
    /// participant — AND the MAR-033 library grant is still in force for the
    /// requesting user. The serving route binds segment/playlist requests to
    /// the session so a leaked session UUID alone is not a bearer credential
    /// for content the requester couldn't watch (defense in depth — content
    /// restriction is enforced at session start/join, and the library grant
    /// is re-checked here on every request so a revoked grant cuts an ongoing
    /// session off immediately). Also gates the dir touch, so a foreign
    /// request can't keep a session's idle watchdog from firing.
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
        // Snapshot the entry facts under the lock; the membership and DB
        // re-checks below must not hold the registry lock across their awaits.
        // Ownership/membership is decided BEFORE the freshness
        // window — a foreign user must never ride a cached grant check.
        let (party_id, library_id) = {
            let mut sessions = self.sessions.lock().await;
            let Some(entry) = sessions.get_mut(session_id) else {
                return false;
            };
            if entry.party_id.is_none() && entry.user_id != user_id.as_str() {
                return false;
            }
            (entry.party_id.clone(), entry.library_id.clone())
        };
        // Party-owned sessions: the requester must be a current participant.
        // The registry lookup is a plain in-memory read — no DB. Membership is
        // resolvable for the whole life of a party-owned session: the room is
        // removed only by teardown, which ends the session in the same step
        // (MAR-049 — the party ends by presence, never by encoder exit).
        if let Some(party_id) = party_id {
            let Some(registry) = &self.party_registry else {
                // Party-owned session without a registry (broken wiring): deny.
                return false;
            };
            if !registry.contains_participant(&party_id, user_id).await {
                return false;
            }
        }
        // MAR-033: the grant can be revoked mid-session (admin UI) — a
        // revoked user must not keep pulling segments. The re-check is
        // throttled to [`GRANT_RECHECK_INTERVAL`] PER REQUESTING USER (sonic
        // M6): the property holds within the window, and the indexed
        // roundtrip — the only DB touch on the hottest serving path — stops
        // running once per window per user instead of once per
        // segment/playlist request. Party-owned sessions share one session
        // among several participants, so the freshness is keyed by user — one
        // member's check must never stand in for another's (a revoked member
        // is cut off within THEIR window, not the room's).
        {
            let sessions = self.sessions.lock().await;
            if let Some(entry) = sessions.get(session_id) {
                if entry
                    .last_grant_check
                    .get(user_id.as_str())
                    .is_some_and(|t| t.elapsed() < GRANT_RECHECK_INTERVAL)
                {
                    return true;
                }
            }
        }
        let allowed = access::can_access_library(pool, false, user_id, &library_id)
            .await
            .unwrap_or(false);
        // Cache the freshness ONLY on an allowed verdict: a denied re-check
        // (revoked grant) must not be hidden for the rest of the window — the
        // stale timestamp makes every subsequent request re-check, so the
        // session is cut off instead of being served once per window.
        if allowed {
            if let Some(entry) = self.sessions.lock().await.get_mut(session_id) {
                entry
                    .last_grant_check
                    .insert(user_id.to_string(), std::time::Instant::now());
            }
        }
        allowed
    }

    /// The session's completion state, for the party sweep (MAR-049):
    /// `Some(true)` = the transcode finished (end of item), `Some(false)` =
    /// still running, `None` = no such session (crashed/ended/never existed).
    pub async fn session_completed(&self, session_id: &str) -> Option<bool> {
        let sessions = self.sessions.lock().await;
        sessions.get(session_id).map(|e| e.completed)
    }

    /// Record a `.ts` segment request — the pause watchdog's clock tick.
    /// Playlist polls must never call this: a paused hls.js client keeps
    /// polling the playlist, and that must not defeat the pause (Fix A /
    /// WI-2). The transcode is NOT resumed here — the session task owns
    /// resume (M5): it re-acquires the released slot first, then SIGCONTs,
    /// so a running transcode always holds a permit. This keeps the fast
    /// path (never suspended) zero-cost and the contention path correct.
    pub async fn note_segment_request(&self, session_id: &str) {
        let mut sessions = self.sessions.lock().await;
        let Some(entry) = sessions.get_mut(session_id) else {
            return;
        };
        entry.last_segment_request = std::time::Instant::now();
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
        // The fs checks run WITHOUT the registry lock: snapshot the
        // ids, drop the lock, probe the dirs, then re-lock to purge only what
        // is still registered. A session id is minted once, so no new session
        // can appear for a probed-dead id between the probe and the purge.
        let ids: Vec<String> = {
            let sessions = self.sessions.lock().await;
            sessions.keys().cloned().collect()
        };
        let mut dead: Vec<String> = Vec::new();
        for id in &ids {
            if !tokio::fs::try_exists(self.cache_dir.join(id))
                .await
                .unwrap_or(false)
            {
                dead.push(id.clone());
            }
        }
        let purged = {
            let mut sessions = self.sessions.lock().await;
            let mut purged = 0_u64;
            for id in &dead {
                if sessions.remove(id.as_str()).is_some() {
                    purged += 1;
                }
            }
            purged
        };

        // The per-user semaphore map is deliberately NOT pruned here: entries
        // are one per user who ever streamed (bounded by the user table) plus
        // one per party that ever minted — and the party entries are pruned
        // by `PartyService` on every room-end path (teardown, retry ceiling),
        // never here: pruning on "all permits available" races an in-flight
        // acquire — the pending permit would land on an orphaned semaphore
        // and the user's cap could be exceeded by one. The party-layer prune
        // is safe only because party mints serialize under the room's
        // session-op lock.

        Ok(removed + purged)
    }
}

/// The per-user transcode-permit key a party's sessions hold (MAR-049): the
/// room's own key, so a shared session never consumes the starter's per-user
/// cap. `MintSpec::client_key` (the same-client replacement id) uses the same
/// value — a party session has one HLS identity, used for both.
pub(crate) fn party_permit_key(party_id: &PartyId) -> String {
    format!("party:{party_id}")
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

/// Whether a suspended party-owned transcode may resume (MAR-049): only
/// while the room's timeline is playing. Segment requests alone are not the
/// resume signal for a party — a member joining a PAUSED room fetches
/// already-transcoded segments to render the frozen frame, and waking the
/// encoder for that is pure waste (and a CPU roar on the server). Solo
/// sessions (no room) and rooms already torn down (requests can't pass the
/// membership gate in the interim anyway) keep today's request-driven resume.
fn party_resume_allowed(room_playing: Option<bool>) -> bool {
    room_playing.unwrap_or(true)
}

/// The room's timeline state for the session being resumed: `Some(playing)`
/// when the session is party-owned and its room still exists, `None` for
/// solo sessions (no registry wired, or no party id on the entry) and for
/// rooms already removed from the registry.
async fn party_room_playing(
    party_registry: &Option<PartyRegistry>,
    sessions: &Arc<Mutex<HashMap<String, SessionEntry>>>,
    session_id: &str,
) -> Option<bool> {
    let Some(registry) = party_registry else {
        return None;
    };
    let party_id = {
        let sessions = sessions.lock().await;
        sessions.get(session_id).and_then(|e| e.party_id.clone())
    };
    let party_id = party_id?;
    registry.transport_playing(&party_id).await
}

/// Whether a suspended session's client is requesting segments again — the
/// task's gate for re-acquiring the slot and SIGCONT (M5).
async fn session_wants_resume(
    sessions: &Arc<Mutex<HashMap<String, SessionEntry>>>,
    session_id: &str,
    pause_grace: Duration,
) -> bool {
    let sessions = sessions.lock().await;
    sessions
        .get(session_id)
        .is_some_and(|e| e.paused && e.last_segment_request.elapsed() < pause_grace)
}

/// Resume a suspended transcode whose client is requesting segments again
/// (M5): re-acquire the released transcode slot (per-user then global, the
/// same order as [`HlsService::start_session`]), then SIGCONT. Returns the
/// re-acquired permits so the session task can store them back — a running
/// transcode always holds its permits. `None` when the slot is still busy
/// (the next pause tick retries), the session vanished, or SIGCONT failed.
async fn resume_suspended_transcode(
    sessions: &Arc<Mutex<HashMap<String, SessionEntry>>>,
    session_id: &str,
    global_sem: &Arc<Semaphore>,
    per_user_sem: &Arc<Semaphore>,
) -> Option<(OwnedSemaphorePermit, OwnedSemaphorePermit)> {
    let reacquired_user =
        tokio::time::timeout(RESUME_SLOT_WAIT, per_user_sem.clone().acquire_owned()).await;
    let up = reacquired_user.ok()?.ok()?;
    let reacquired_global =
        tokio::time::timeout(RESUME_SLOT_WAIT, global_sem.clone().acquire_owned()).await;
    let gp = reacquired_global.ok()?.ok()?; // `up` drops with the return
    let mut sessions = sessions.lock().await;
    let entry = sessions.get_mut(session_id)?;
    let pid = entry.transcode_pid?;
    // SAFETY: `pid` is the transcode we spawned and just re-acquired the slot
    // for; SIGCONT is async-signal-safe and never blocks. ESRCH means the
    // process was killed externally — the completion path clears the pid
    // under this lock. Justification: WI-2 (MAR-124) pause watchdog.
    let rc = unsafe { libc::kill(pid as i32, libc::SIGCONT) };
    if rc == 0 {
        entry.paused = false;
        tracing::info!(
            session_id = %session_id,
            "HLS transcode resumed (segment requested; slot re-acquired)"
        );
        Some((up, gp))
    } else {
        None
    }
}

/// Suspend the session's transcode (SIGSTOP) when no `.ts` segment has been
/// requested for `pause_grace` — the pause watchdog (Fix A / WI-2). Playlist
/// polls never update `last_segment_request`, so a paused hls.js client gets
/// suspended instead of burning CPU transcribing the whole file at 5.7×.
/// Returns `true` when the transcode was just suspended — the session task
/// then releases the transcode slot (M5).
///
/// Safety: with `-hls_list_size 0` the playlist only grows and referenced
/// segments are immutable, so a mid-write SIGSTOP can never serve a partial
/// segment; on resume ffmpeg simply finishes the file.
async fn maybe_pause_transcode(
    sessions: &Arc<Mutex<HashMap<String, SessionEntry>>>,
    session_id: &str,
    pause_grace: Duration,
) -> bool {
    let mut sessions = sessions.lock().await;
    let Some(entry) = sessions.get_mut(session_id) else {
        return false;
    };
    let Some(pid) = entry.transcode_pid else {
        return false;
    };
    if entry.paused || entry.last_segment_request.elapsed() < pause_grace {
        return false;
    }
    // SAFETY: `pid` is the transcode we spawned (registered at session
    // start); SIGSTOP is async-signal-safe and never blocks. ESRCH means the
    // process already exited — the completion path clears the pid, so this
    // is a race, not a real suspend target (the rc check skips it). The
    // pid-reuse window is closed: the zombie holds the pid until `wait()`
    // reaps it and the completion path clears `transcode_pid` immediately
    // after, under the same lock (L13). Justification: WI-2 (MAR-124) pause
    // watchdog.
    let rc = unsafe { libc::kill(pid as i32, libc::SIGSTOP) };
    if rc == 0 {
        entry.paused = true;
        tracing::info!(
            session_id = %session_id,
            pause_grace_s = pause_grace.as_secs(),
            "HLS transcode suspended (no segment requests)"
        );
        true
    } else {
        false
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn clamp_session_start_bounds_near_end_anchors_by_the_real_video_end() {
        // The container duration (3177.63 s) can overstate the encodable
        // video end (3161.93 s — the skip-credits dead-zone report): an
        // anchor in the gap makes ffmpeg exit with zero segments.
        let container = 3_177.63;
        let video_end = 3_161.93;

        // An anchor inside the gap (the skip-credits target) clamps to
        // video end − 1 s so the tail has runway.
        assert!(
            (clamp_session_start(3_176.63, container, Some(video_end)) - 3_160.93).abs() < 0.001
        );
        // A near-end anchor BEFORE the video end is untouched.
        assert!((clamp_session_start(3_100.0, container, Some(video_end)) - 3_100.0).abs() < 0.001);
        // Mid-file starts never consult the video end (no probe needed).
        assert!((clamp_session_start(754.0, container, Some(video_end)) - 754.0).abs() < 0.001);
    }

    #[test]
    fn clamp_session_start_falls_back_to_the_container_duration_without_a_video_end() {
        // Probe failure / stream without a duration → the container clamp
        // (today's behavior) — never a negative or absurd anchor.
        let container = 3_177.63;
        assert!((clamp_session_start(3_200.0, container, None) - container).abs() < 0.001);
        assert!((clamp_session_start(500.0, container, None) - 500.0).abs() < 0.001);
        // A degenerate video end (shorter than the runway) floors at 0.
        assert_eq!(clamp_session_start(3_176.0, container, Some(0.4)), 0.0);
    }

    #[test]
    fn first_positive_segment_parses_the_referenced_file_only_for_real_extinf() {
        // Junk (`#EXTINF:0`) and discontinuity/comment lines between the
        // entry and its filename must not confuse the parser.
        assert_eq!(
            first_positive_segment("#EXTM3U\n#EXT-X-VERSION:3\n#EXTINF:0.000000,\nseg_000.ts\n"),
            None,
            "EXTINF:0 is junk, not a segment"
        );
        assert_eq!(
            first_positive_segment(
                "#EXTM3U\n#EXTINF:6.000000,\n#EXT-X-DISCONTINUITY\nseg_001.ts\n"
            )
            .as_deref(),
            Some("seg_001.ts"),
            "the filename is the first non-comment line after a real EXTINF"
        );
        assert_eq!(first_positive_segment("#EXTM3U\n#EXT-X-ENDLIST\n"), None);
    }

    #[tokio::test]
    async fn session_has_playable_content_distinguishes_real_segments_from_dead_anchor_junk() {
        // A dead anchor (past the video's last frame) yields at most an
        // `#EXTINF:0` junk segment (or nothing); a real session's playlist
        // carries positive `#EXTINF` durations. The anchor-retry loop keys on
        // this distinction.
        let tmp = tempfile::tempdir().expect("tempdir");
        let tier = tmp.path().join("1080p");
        std::fs::create_dir_all(&tier).unwrap();

        // Nothing written yet → no content.
        assert!(!session_has_playable_content(tmp.path()).await);

        // Junk: `#EXTINF:0.000000` (zero-frame anchor).
        std::fs::write(
            tier.join("playlist.m3u8"),
            "#EXTM3U\n#EXT-X-VERSION:3\n#EXTINF:0.000000,\nseg_000.ts\n",
        )
        .unwrap();
        assert!(
            !session_has_playable_content(tmp.path()).await,
            "EXTINF:0 is not content"
        );

        // A real positive-EXTINF playlist with no probing failure (the segment
        // file is absent, so the probe fails and the playlist verdict stands)
        // → content.
        std::fs::write(
            tier.join("playlist.m3u8"),
            "#EXTM3U\n#EXT-X-VERSION:3\n#EXTINF:6.000000,\nseg_001.ts\n",
        )
        .unwrap();
        assert!(session_has_playable_content(tmp.path()).await);

        // The master playlist at the session root is never mistaken for a tier
        // playlist (it holds no EXTINF lines).
        std::fs::write(
            tmp.path().join("master.m3u8"),
            "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=100,RESOLUTION=1920x1080\n1080p/playlist.m3u8\n",
        )
        .unwrap();
        assert!(session_has_playable_content(tmp.path()).await);
    }

    /// Writes a session dir whose 1080p tier playlist references a real
    /// (positive-EXTINF) `seg_000.ts` — the audio-only/video probes below
    /// decide whether that segment counts as playable.
    fn write_positive_session(session: &Path) {
        let tier = session.join("1080p");
        std::fs::create_dir_all(&tier).unwrap();
        std::fs::write(
            tier.join("playlist.m3u8"),
            "#EXTM3U\n#EXT-X-VERSION:3\n#EXTINF:6.000000,\nseg_000.ts\n",
        )
        .unwrap();
    }

    #[tokio::test]
    async fn session_has_playable_content_rejects_a_positive_extinf_audio_only_tail() {
        // The Example Title-style dead zone: the anchor sits past the video's last
        // frame but the audio track survives, so ffmpeg writes positive-
        // EXTINF segments that are AUDIO ONLY. The playlist says "content" —
        // a client handed such a session never receives a video frame and
        // stalls at loading. The video probe must reject it so the anchor
        // backs off into real video.
        let tmp = tempfile::tempdir().expect("tempdir");
        write_positive_session(tmp.path());
        let fake = crate::test_support::write_fake_ffprobe(tmp.path(), "echo 'audio,48'");
        assert!(
            !session_has_playable_content_with_ffprobe(tmp.path(), &fake).await,
            "an audio-only tail is not playable content"
        );
    }

    #[tokio::test]
    async fn session_has_playable_content_accepts_a_segment_with_real_video() {
        let tmp = tempfile::tempdir().expect("tempdir");
        write_positive_session(tmp.path());
        let fake = crate::test_support::write_fake_ffprobe(
            tmp.path(),
            "echo 'video,41'; echo 'audio,142'",
        );
        assert!(session_has_playable_content_with_ffprobe(tmp.path(), &fake).await);
    }

    #[tokio::test]
    async fn session_has_playable_content_accepts_a_mapped_but_empty_video_stream() {
        // Some ffmpeg builds write the mapped video stream's headers even
        // when the dead anchor produced zero video packets (`nb_read_packets`
        // prints N/A) — the empty stream must not count as playable.
        let tmp = tempfile::tempdir().expect("tempdir");
        write_positive_session(tmp.path());
        let fake = crate::test_support::write_fake_ffprobe(
            tmp.path(),
            "echo 'video,N/A'; echo 'audio,48'",
        );
        assert!(!session_has_playable_content_with_ffprobe(tmp.path(), &fake).await);
    }

    #[tokio::test]
    async fn session_has_playable_content_falls_back_to_the_playlist_when_probing_fails() {
        // ffprobe unavailable/hiccup: a healthy session must not be churned by
        // the retry — the pre-probe (positive-EXTINF) verdict stands.
        let tmp = tempfile::tempdir().expect("tempdir");
        write_positive_session(tmp.path());
        let fake = crate::test_support::write_fake_ffprobe(tmp.path(), "exit 1");
        assert!(session_has_playable_content_with_ffprobe(tmp.path(), &fake).await);
    }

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
        register_test_session_with_party(service, session_id, owner, library_id, client_id, None)
            .await
    }

    /// Same as [`register_test_session`] with an explicit party id — for the
    /// MAR-049 serving-gate tests.
    async fn register_test_session_with_party(
        service: &HlsService,
        session_id: &str,
        owner: &str,
        library_id: &LibraryId,
        client_id: Option<&str>,
        party_id: Option<PartyId>,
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
                party_id,
                cancel: tx,
                transcode_pid: None,
                paused: false,
                last_segment_request: std::time::Instant::now(),
                last_grant_check: HashMap::new(),
            },
        );
        rx
    }

    /// Party ops that mint canned sessions (no ffmpeg) but forward completion
    /// to a REAL `HlsService` — lets the party sweep answer session health
    /// against the very session the serving gate checks, end to end, without a
    /// transcode.
    #[derive(Clone)]
    struct ForwardingPartyOps {
        service: HlsService,
    }

    impl crate::services::party::PartySessionOps for ForwardingPartyOps {
        fn start_playback_session<'a>(
            &'a self,
            _stream: &'a StreamService,
            _playback: &'a PlaybackService,
            _events: &'a EventBus,
            _request: PlaybackRequest,
            options: HlsSessionOptions,
        ) -> futures_util::future::BoxFuture<'a, Result<StartedHlsSession, HlsServiceError>>
        {
            let session_id = options
                .party_id
                .as_ref()
                .map(|pid| format!("sess:{pid}"))
                .unwrap_or_else(|| "sess".to_string());
            Box::pin(async move {
                Ok(StartedHlsSession {
                    info: HlsSessionInfo {
                        session_id,
                        session_dir: PathBuf::from("/tmp/party-tail-test"),
                        master_playlist_path: PathBuf::from("/tmp/party-tail-test/master.m3u8"),
                        tiers: vec![],
                    },
                    start_seconds: options.start_seconds,
                    duration_seconds: 7_200.0,
                })
            })
        }

        fn end_session<'a>(
            &'a self,
            _session_id: &'a str,
            _user_id: &'a UserId,
            _is_admin: bool,
        ) -> futures_util::future::BoxFuture<'a, Result<(), HlsServiceError>> {
            Box::pin(async { Ok(()) })
        }

        fn session_completed<'a>(
            &'a self,
            session_id: &'a str,
        ) -> futures_util::future::BoxFuture<'a, Option<bool>> {
            let service = self.service.clone();
            Box::pin(async move { service.session_completed(session_id).await })
        }

        fn prune_party_permit<'a>(
            &'a self,
            _party_id: &'a PartyId,
        ) -> futures_util::future::BoxFuture<'a, ()> {
            Box::pin(async {})
        }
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
    async fn end_session_removes_the_session_dir_and_entry() {
        // Fix E: `end_session` tears the session dir down itself instead of
        // delegating to the (possibly already exited) session task — a
        // completed session's dir must not linger until the TTL cleanup.
        let (_tmp, cache) = test_cache_dir();
        let service = HlsService::new(cache, 3600, 1, 1);
        let session_id = uuid::Uuid::new_v4().to_string();
        register_test_session(
            &service,
            &session_id,
            "550e8400-e29b-41d4-a716-446655440000",
            &test_library_id(),
            None,
        )
        .await;

        // A real session dir with a segment file.
        let dir = service.session_dir(&session_id).expect("valid session dir");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("segment_000.ts"), b"seg").unwrap();

        service
            .end_session(
                &session_id,
                &test_user("550e8400-e29b-41d4-a716-446655440000"),
                false,
            )
            .await
            .expect("end owned session");

        assert!(!dir.exists(), "session dir must be removed by end_session");
        assert!(
            !service.sessions.lock().await.contains_key(&session_id),
            "registry entry must be gone after end_session"
        );
    }

    // ── Fix A: pause watchdog (WI-2 / MAR-124) ───────────────────────────

    /// The process state letter from `/proc/<pid>/stat` (Linux): `T` = stopped.
    #[cfg(target_os = "linux")]
    fn proc_state(pid: u32) -> Option<char> {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        let after_comm = stat.rsplit_once(')')?.1;
        after_comm.split_whitespace().next()?.chars().next()
    }

    #[cfg(target_os = "linux")]
    async fn wait_for_proc_state(pid: u32, want: char) -> bool {
        for _ in 0..100 {
            if proc_state(pid) == Some(want) {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        proc_state(pid) == Some(want)
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn sigstop_sigcont_round_trip_suspends_and_resumes_child() {
        // The raw signal mechanics the pause watchdog relies on: SIGSTOP puts
        // a child into the `T` state, SIGCONT brings it back to running.
        let mut child = tokio::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .expect("spawn sleep");
        let pid = child.id().expect("child pid");

        // SAFETY: our own spawned child; test-only signal use.
        assert_eq!(unsafe { libc::kill(pid as i32, libc::SIGSTOP) }, 0);
        assert!(wait_for_proc_state(pid, 'T').await, "child must stop");

        // SAFETY: same child as above.
        assert_eq!(unsafe { libc::kill(pid as i32, libc::SIGCONT) }, 0);
        assert!(
            wait_for_proc_state(pid, 'S').await,
            "child must resume (sleeping)"
        );

        let _ = child.kill().await;
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn maybe_pause_transcode_suspends_a_stale_session() {
        // A session whose last `.ts` request is older than the grace gets its
        // transcode SIGSTOPped — the pause watchdog's core behavior — and a
        // segment request resumes it.
        let (_tmp, cache) = test_cache_dir();
        let service = HlsService::new(cache, 3600, 1, 1);
        let session_id = uuid::Uuid::new_v4().to_string();
        let mut child = tokio::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .expect("spawn sleep");
        let pid = child.id().expect("child pid");
        let _rx = register_test_session(
            &service,
            &session_id,
            "550e8400-e29b-41d4-a716-446655440000",
            &test_library_id(),
            None,
        )
        .await;
        {
            let mut sessions = service.sessions.lock().await;
            let entry = sessions.get_mut(&session_id).expect("entry");
            entry.transcode_pid = Some(pid);
            entry.last_segment_request = std::time::Instant::now() - Duration::from_secs(60);
        }

        maybe_pause_transcode(&service.sessions, &session_id, Duration::from_secs(20)).await;

        assert!(
            wait_for_proc_state(pid, 'T').await,
            "stale session's transcode must be suspended"
        );
        assert!(service.sessions.lock().await[&session_id].paused);

        // M5: a segment request clocks the watchdog but does NOT resume — the
        // session task owns resume so the transcode slot can be re-acquired
        // first (a running transcode always holds its permits).
        service.note_segment_request(&session_id).await;
        assert!(
            service.sessions.lock().await[&session_id].paused,
            "resume is task-owned"
        );
        assert_eq!(
            proc_state(pid),
            Some('T'),
            "no premature resume — the slot gate is the task's"
        );
        assert!(
            session_wants_resume(&service.sessions, &session_id, Duration::from_secs(20)).await,
            "a recent segment request marks the session as wanting resume"
        );

        // The task's resume half: re-acquire the released slot, then SIGCONT.
        let per_user_sem = service
            .per_user_semaphore("550e8400-e29b-41d4-a716-446655440000")
            .await;
        let (up, gp) = resume_suspended_transcode(
            &service.sessions,
            &session_id,
            &service.semaphore,
            &per_user_sem,
        )
        .await
        .expect("the slot is free — resume must re-acquire and continue");
        drop(up);
        drop(gp);
        assert!(
            wait_for_proc_state(pid, 'S').await,
            "a resumed session's transcode must be running again"
        );
        assert!(!service.sessions.lock().await[&session_id].paused);

        let _ = child.kill().await;
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn maybe_pause_transcode_skips_fresh_and_already_paused_sessions() {
        let (_tmp, cache) = test_cache_dir();
        let service = HlsService::new(cache, 3600, 1, 1);
        let session_id = uuid::Uuid::new_v4().to_string();
        let mut child = tokio::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .expect("spawn sleep");
        let pid = child.id().expect("child pid");
        let _rx = register_test_session(
            &service,
            &session_id,
            "550e8400-e29b-41d4-a716-446655440000",
            &test_library_id(),
            None,
        )
        .await;
        {
            let mut sessions = service.sessions.lock().await;
            let entry = sessions.get_mut(&session_id).expect("entry");
            entry.transcode_pid = Some(pid);
            // Fresh: last request within the grace → no suspend.
            entry.last_segment_request = std::time::Instant::now();
        }

        maybe_pause_transcode(&service.sessions, &session_id, Duration::from_secs(20)).await;
        assert!(!service.sessions.lock().await[&session_id].paused);

        // Already paused → no double signal (flag stays, process untouched).
        {
            let mut sessions = service.sessions.lock().await;
            let entry = sessions.get_mut(&session_id).expect("entry");
            entry.last_segment_request = std::time::Instant::now() - Duration::from_secs(60);
            entry.paused = true;
        }
        maybe_pause_transcode(&service.sessions, &session_id, Duration::from_secs(20)).await;
        assert!(service.sessions.lock().await[&session_id].paused);
        assert_ne!(
            proc_state(pid),
            Some('T'),
            "already-paused session must not be double-suspended"
        );

        let _ = child.kill().await;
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
            .cancel_sessions_for_client(alice, Some("tab-1"), None)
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
        service.cancel_sessions_for_client(alice, None, None).await;
        assert!(!*anonymous_rx.borrow(), "anonymous sessions are left alone");
    }

    #[tokio::test]
    async fn session_owner_rechecks_the_library_grant_after_revocation() {
        // MAR-033 on the serving path: a revoked grant must cut an ongoing
        // session off — the session UUID alone must not keep serving content
        // the user can no longer watch. The re-check is throttled to
        // GRANT_RECHECK_INTERVAL per session (sonic M6), so revocation lands
        // within one window.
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

        // No grant yet → denied (the FIRST request always performs a real
        // check — `last_grant_check` starts empty/stale).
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

        // Revoke mid-session. Within the throttle window the cached decision
        // stands (the check's frequency is capped — that IS the M6 fix); once
        // the window elapses, the next request performs the real re-check and
        // the revocation cuts the session off.
        crate::models::user_library::revoke(&db.handle, user.id.clone(), lib.id)
            .await
            .expect("revoke");
        assert!(
            service
                .session_owner(&db.pool, &session_id, &user.id, false)
                .await,
            "within the re-check window the cached decision stands (throttle)"
        );
        {
            let mut sessions = service.sessions.lock().await;
            sessions
                .get_mut(&session_id)
                .expect("entry")
                .last_grant_check
                .insert(
                    user.id.to_string(),
                    std::time::Instant::now() - GRANT_RECHECK_INTERVAL,
                );
        }
        assert!(
            !service
                .session_owner(&db.pool, &session_id, &user.id, false)
                .await,
            "revoked grant must cut the session off after the re-check window"
        );
        // A denied re-check is never cached (eagle-eye Must Fix): the next
        // request re-checks too — the session stays cut off, not served once
        // per window.
        assert!(
            !service
                .session_owner(&db.pool, &session_id, &user.id, false)
                .await,
            "a denied re-check must not be cached for the window"
        );

        // Admins always serve.
        assert!(
            service
                .session_owner(&db.pool, &session_id, &user.id, true)
                .await,
            "admins bypass the grant check"
        );
    }

    #[test]
    fn party_resume_allowed_requires_a_playing_room() {
        // A party-owned session's suspended transcode resumes only while the
        // room's timeline is playing: a member joining a PAUSED room fetches
        // already-transcoded segments to render the frozen frame, and waking
        // the encoder for that is pure waste (MAR-049).
        assert!(
            !party_resume_allowed(Some(false)),
            "paused room: transcode stays suspended"
        );
        assert!(
            party_resume_allowed(Some(true)),
            "playing room: request-driven resume"
        );
        // Solo sessions (and rooms already gone) keep the request-driven
        // resume — no room means no party gate.
        assert!(party_resume_allowed(None), "no room: allow");
    }

    #[tokio::test]
    async fn party_session_serves_participants_and_rechecks_each_grants() {
        // MAR-049 serving gate: a party-owned session serves any current
        // participant (not just the owner), denies non-participants, and the
        // throttled MAR-033 re-check runs per REQUESTING participant — a
        // revoked member is cut off while a still-granted one keeps serving,
        // and one member's fresh check never masks another's revoked grant
        // (the freshness cache is keyed by user, not by session).
        use crate::services::party::{PartyActor, PartyService};
        let db = crate::test_support::test_db().await;
        let registry = PartyRegistry::default();

        let alice = crate::test_support::seed_user(&db.handle, "alice", false).await;
        let mom = crate::test_support::seed_user(&db.handle, "mom", false).await;
        let outsider = crate::test_support::seed_user(&db.handle, "outsider", false).await;
        let lib = crate::test_support::seed_library(
            &db.handle,
            "PartyLib",
            crate::models::library::LibraryType::Movie,
            "",
        )
        .await;
        let item = crate::test_support::seed_media_item(&db.handle, &lib.id, "/movies/p.mkv").await;
        crate::models::user_library::grant(&db.handle, alice.id.clone(), lib.id.clone())
            .await
            .expect("grant alice");
        crate::models::user_library::grant(&db.handle, mom.id.clone(), lib.id.clone())
            .await
            .expect("grant mom");
        crate::models::user_library::grant(&db.handle, outsider.id.clone(), lib.id.clone())
            .await
            .expect("grant outsider");

        // A real party with alice + mom seated (create/join need no ops).
        let parties = PartyService::new(db.pool.clone(), registry.clone());
        let actor = |uid: &crate::domain::UserId| PartyActor {
            user_id: uid.clone(),
            is_admin: false,
            display_name: "member".to_string(),
            avatar_key: None,
            restriction: None,
        };
        let party = parties
            .create(&actor(&alice.id), item.id.clone())
            .await
            .expect("create");
        parties
            .join(&actor(&mom.id), &party.id)
            .await
            .expect("join mom");

        let (_tmp, cache) = test_cache_dir();
        let service = HlsService::new(cache, 3600, 1, 1).with_party_registry(registry);
        let session_id = uuid::Uuid::new_v4().to_string();
        let _rx = register_test_session_with_party(
            &service,
            &session_id,
            alice.id.as_str(),
            &lib.id,
            None,
            Some(party.id.clone()),
        )
        .await;

        // Current participants serve (membership, not single-owner).
        assert!(
            service
                .session_owner(&db.pool, &session_id, &alice.id, false)
                .await,
            "creator serves"
        );
        assert!(
            service
                .session_owner(&db.pool, &session_id, &mom.id, false)
                .await,
            "joined participant serves — not just the owner"
        );
        // A GRANTED user with no seat is still denied — membership gates first.
        assert!(
            !service
                .session_owner(&db.pool, &session_id, &outsider.id, false)
                .await,
            "granted-but-not-seated user is denied"
        );

        // Revoke ALICE only: after the re-check window she is cut off, while
        // MOM — whose own grant still holds — keeps serving (the re-check is
        // per requesting participant, never a shared cached verdict).
        crate::models::user_library::revoke(&db.handle, alice.id.clone(), lib.id.clone())
            .await
            .expect("revoke alice");
        // Force alice's OWN re-check window stale (her earlier checks cached
        // her grant under her own key).
        {
            let mut sessions = service.sessions.lock().await;
            sessions
                .get_mut(&session_id)
                .expect("entry")
                .last_grant_check
                .insert(
                    alice.id.to_string(),
                    std::time::Instant::now() - GRANT_RECHECK_INTERVAL,
                );
        }
        assert!(
            !service
                .session_owner(&db.pool, &session_id, &alice.id, false)
                .await,
            "revoked participant is cut off"
        );
        {
            let mut sessions = service.sessions.lock().await;
            sessions
                .get_mut(&session_id)
                .expect("entry")
                .last_grant_check
                .insert(
                    mom.id.to_string(),
                    std::time::Instant::now() - GRANT_RECHECK_INTERVAL,
                );
        }
        assert!(
            service
                .session_owner(&db.pool, &session_id, &mom.id, false)
                .await,
            "a still-granted participant keeps serving"
        );
        // MOM's just-refreshed check must NOT stand in for ALICE: her own key
        // is still stale (a denied re-check is never cached), so her next
        // request performs a real re-check and stays cut off — the per-user
        // freshness cache is the point of this test.
        assert!(
            !service
                .session_owner(&db.pool, &session_id, &alice.id, false)
                .await,
            "one member's fresh check must not mask another's revoked grant"
        );

        // Admins serve regardless of membership.
        assert!(
            service
                .session_owner(&db.pool, &session_id, &outsider.id, true)
                .await,
            "admins bypass the membership check"
        );
    }

    #[tokio::test]
    async fn completed_party_session_keeps_serving_while_the_room_is_alive() {
        // MAR-049 1S: the party ends by presence, never by encoder exit — the
        // room stays alive after the transcode completes, so membership stays
        // resolvable through the registry and the completed dir keeps serving
        // its tail to the members (a far seek into the final minutes leaves
        // more tail than any client has buffered). No seal exists: once the
        // LAST member leaves, teardown ends the session in the same step as
        // the room removal, so no state ever needs frozen membership.
        use crate::services::party::{PartyActor, PartyService};
        let db = crate::test_support::test_db().await;
        let registry = PartyRegistry::default();

        let alice = crate::test_support::seed_user(&db.handle, "alice", false).await;
        let mom = crate::test_support::seed_user(&db.handle, "mom", false).await;
        let outsider = crate::test_support::seed_user(&db.handle, "outsider", false).await;
        let lib = crate::test_support::seed_library(
            &db.handle,
            "PartyLib",
            crate::models::library::LibraryType::Movie,
            "",
        )
        .await;
        let item =
            crate::test_support::seed_media_item(&db.handle, &lib.id, "/movies/tail.mkv").await;
        for user in [&alice, &mom, &outsider] {
            crate::models::user_library::grant(&db.handle, user.id.clone(), lib.id.clone())
                .await
                .expect("grant");
        }

        let actor = |uid: &crate::domain::UserId| PartyActor {
            user_id: uid.clone(),
            is_admin: false,
            display_name: "member".to_string(),
            avatar_key: None,
            restriction: None,
        };
        let (_tmp, cache) = test_cache_dir();
        let service = HlsService::new(cache, 3600, 1, 1).with_party_registry(registry.clone());
        let stream = crate::services::StreamService::new(db.pool.clone());
        let playback = crate::services::PlaybackService::new(db.pool.clone());
        let events = crate::events::EventBus::new();
        let parties = PartyService::new(db.pool.clone(), registry.clone()).with_session_ops(
            ForwardingPartyOps {
                service: service.clone(),
            },
        );

        let party = parties
            .create(&actor(&alice.id), item.id.clone())
            .await
            .expect("create");
        parties
            .join(&actor(&mom.id), &party.id)
            .await
            .expect("join mom");
        parties
            .start(&actor(&alice.id), &party.id, &stream, &playback, &events)
            .await
            .expect("start");
        // The forwarding ops minted `sess:{party_id}` — register the same id in
        // the serving service so completion acts on the real entry.
        let session_id = format!("sess:{}", party.id);
        let _rx = register_test_session_with_party(
            &service,
            &session_id,
            alice.id.as_str(),
            &lib.id,
            None,
            Some(party.id.clone()),
        )
        .await;

        // The transcode of the (final-minutes) window finishes.
        {
            let mut sessions = service.sessions.lock().await;
            sessions.get_mut(&session_id).expect("entry").completed = true;
        }

        // The next sweep must leave the party alone (no ended, no removal).
        parties
            .sweep_tick(std::time::Instant::now(), &stream, &playback, &events)
            .await;
        assert!(
            registry.contains_participant(&party.id, &alice.id).await,
            "the room survives item completion"
        );

        // The members still serve the completed tail through the registry...
        assert!(
            service
                .session_owner(&db.pool, &session_id, &alice.id, false)
                .await,
            "member serves the completed tail while the room is alive"
        );
        assert!(
            service
                .session_owner(&db.pool, &session_id, &mom.id, false)
                .await,
            "member serves the completed tail while the room is alive"
        );
        // ...and a granted-but-never-seated user never does.
        assert!(
            !service
                .session_owner(&db.pool, &session_id, &outsider.id, false)
                .await,
            "an outsider never serves the tail"
        );

        // The LAST member leaving tears the room down (teardown ends the
        // session too — departure is the lifecycle end). Once the room is
        // gone, membership can no longer be resolved, so serving stops.
        parties
            .leave(&actor(&mom.id), &party.id)
            .await
            .expect("mom leaves");
        parties
            .leave(&actor(&alice.id), &party.id)
            .await
            .expect("alice leaves");
        assert!(
            !registry.contains_participant(&party.id, &alice.id).await,
            "the room was removed with the last leave"
        );
        assert!(
            !service
                .session_owner(&db.pool, &session_id, &alice.id, false)
                .await,
            "no serving once the room is gone"
        );
    }

    #[tokio::test]
    async fn party_session_without_a_registry_denies_serving() {
        // Defensive wiring check: a party-owned session on an HlsService that
        // was never given the shared registry must not serve anyone
        // non-admin (broken wiring must fail closed, not open).
        let db = crate::test_support::test_db().await;
        let alice = crate::test_support::seed_user(&db.handle, "alice", false).await;
        let (_tmp, cache) = test_cache_dir();
        let service = HlsService::new(cache, 3600, 1, 1);
        let session_id = uuid::Uuid::new_v4().to_string();
        let _rx = register_test_session_with_party(
            &service,
            &session_id,
            alice.id.as_str(),
            &crate::domain::LibraryId::new(),
            None,
            Some(PartyId::new()),
        )
        .await;
        assert!(
            !service
                .session_owner(&db.pool, &session_id, &alice.id, false)
                .await,
            "party-owned session without a registry denies serving"
        );
        assert!(
            service
                .session_owner(&db.pool, &session_id, &alice.id, true)
                .await,
            "admins still serve"
        );
    }
}
