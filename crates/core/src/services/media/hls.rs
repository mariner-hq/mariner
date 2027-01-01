//! HLS service: adaptive-bitrate session orchestration — session dirs, one
//! ffmpeg process per session on the fixed rendition ladder, and lifecycle.

use crate::PartyId;
use crate::events::{EventBus, StreamStarted};
use crate::parental::ContentRestriction;
use crate::services::access;
use crate::services::media::source_color::from_tech_info;
use crate::services::parental::assert_item_viewable;
use crate::services::party::PartyRegistry;
use crate::services::{
    PlaybackService, PlaybackSessionOptions, ServiceError, StreamError, StreamMetadata,
    StreamService, SubtitleBurnIn, SubtitleService,
};
use crate::{ItemId, LibraryId, SubtitleId, UserId};
use mariner_db::models::error::ModelError;
use mariner_db::models::{media_item, technical_info};
use mariner_media::color::ColorPlan;
use mariner_media::hardware::LadderEncoder;
use mariner_media::hls::session_has_playable_content;
use mariner_media::hls::{self, HlsError, RenditionTier};
use mariner_media::probe;
use mariner_media::process::{STDERR_SETTLE_TIMEOUT, StallTracker};
use mariner_media::transcode::{audio_encoder_for, video_encoder_for};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use thiserror::Error;
use tokio::sync::{Mutex as AsyncMutex, OwnedSemaphorePermit, Semaphore, watch};

mod lifecycle;
mod supervisor;
use lifecycle::{SessionShareKey, ShareScope, SourceIdentity, reader_key};

// Re-exported so the API route layer never depends on `mariner-media` directly.
pub use mariner_media::hls::resolve_session_file_path;
// Same reason: segment-completeness verification stays out of the serving route's deps.
pub use mariner_media::hls::segment_is_complete;

#[derive(Debug, Clone)]
pub struct HlsSessionInfo {
    pub session_id: String,
    pub session_dir: PathBuf,
    pub master_playlist_path: PathBuf,
    /// Active tiers, capped at source resolution (a single "source" passthrough tier below the floor).
    pub tiers: Vec<RenditionTier>,
    /// Delivered dynamic range: `sdr`, `sdr_tone_mapped`, `hdr10`, `hlg`, or `sdr10`.
    pub delivered_mode: String,
}

/// Who an HLS session belongs to, as reported by admin diagnostics. Never carries
/// the share token: that is a bearer credential and stays server-side.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HlsSessionScope {
    User {
        /// The owning user — also the session's permit/owner key.
        user_id: String,
    },
    Party {
        party_id: PartyId,
    },
    Guest,
}

/// The source revision a session was minted against (the remux cache key's mtime+size identity).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HlsSourceIdentity {
    pub modified_unix_secs: i64,
    pub size_bytes: u64,
}

/// Read-only snapshot of one session for admin diagnostics — a copy of the registry
/// facts, so reading it cannot perturb the session.
#[derive(Debug, Clone, PartialEq)]
pub struct HlsSessionSnapshot {
    pub session_id: String,
    pub item_id: ItemId,
    pub library_id: LibraryId,
    pub scope: HlsSessionScope,
    /// Transcode finished; the entry lingers only to serve the tail until TTL cleanup.
    pub completed: bool,
    /// A live unpaused producer holds the global + per-user slots (a suspended one releases both).
    pub holds_transcode_slot: bool,
    /// SIGSTOPped by the pause watchdog.
    pub paused: bool,
    pub transcode_pid: Option<u32>,
    pub reader_count: usize,
    /// Segment readers in flight, bounded by `MAX_SEGMENT_READERS_PER_SESSION`.
    pub segment_readers_in_flight: u32,
    pub segments_served: u64,
    /// Source revision encoded, when minted from a real start (test entries may lack it).
    pub source: Option<HlsSourceIdentity>,
    pub start_seconds: f64,
    pub tier_names: Vec<String>,
    /// Ladder audio: `Some(true)` = passthrough, `Some(false)` = AAC, `None` = unknown (test entries).
    pub audio_passthrough: Option<bool>,
    pub output_codec: Option<&'static str>,
    pub started_at: std::time::Instant,
    /// Newest of: last `.ts` request, reader attach, or session start.
    pub last_activity_at: std::time::Instant,
}

/// Test-only fixture for `register_test_session_for_diagnostics`; never in a production build.
#[cfg(any(test, feature = "test-utils"))]
#[derive(Debug, Clone)]
pub struct HlsTestSessionSeed {
    pub session_id: String,
    pub item_id: ItemId,
    pub library_id: LibraryId,
    pub scope: HlsSessionScope,
    pub completed: bool,
    pub producer_live: bool,
    pub paused: bool,
    pub transcode_pid: Option<u32>,
    pub reader_count: usize,
    pub segments_served: u64,
    pub source: Option<HlsSourceIdentity>,
    pub start_seconds: f64,
}

/// Who wants to play what — the request context for `start_playback_session`.
#[derive(Debug, Clone)]
pub struct PlaybackRequest {
    pub item_id: ItemId,
    pub user_id: UserId,
    pub is_admin: bool,
    /// Parental restriction; restricted items report as not found.
    pub restriction: Option<ContentRestriction>,
}

/// Everything the API needs to build the response, plus the effective start/duration.
/// report to the seek bar.
#[derive(Debug, Clone)]
pub struct StartedHlsSession {
    pub info: HlsSessionInfo,
    pub start_seconds: f64,
    /// Probed duration in seconds (0 when not probed yet).
    pub duration_seconds: f64,
}

/// Who an HLS session belongs to: users are owner-or-admin, guests bind to a share
/// token that the API layer re-validates on every serve request.
#[derive(Debug, Clone)]
pub enum HlsSessionOwner {
    User {
        user_id: UserId,
        library_id: LibraryId,
    },
    Guest {
        token: String,
        library_id: LibraryId,
    },
}

impl HlsSessionOwner {
    /// Re-checked at serve time against the requester's grants (users) or token scope (guests).
    fn library_id(&self) -> &LibraryId {
        match self {
            HlsSessionOwner::User { library_id, .. }
            | HlsSessionOwner::Guest { library_id, .. } => library_id,
        }
    }

    /// Session identity for the per-user permit and same-client replacement.
    /// Guests use a token-scoped key so one share link shares one cap.
    fn owner_key(&self) -> String {
        match self {
            HlsSessionOwner::User { user_id, .. } => user_id.as_str().to_string(),
            HlsSessionOwner::Guest { token, .. } => guest_permit_key(token),
        }
    }

    fn guest_token(&self) -> Option<&str> {
        match self {
            HlsSessionOwner::User { .. } => None,
            HlsSessionOwner::Guest { token, .. } => Some(token),
        }
    }
}

#[derive(Error, Debug)]
#[non_exhaustive]
pub enum HlsServiceError {
    #[error(transparent)]
    Hls(#[from] HlsError),

    #[error("media item not found: {0}")]
    ItemNotFound(String),

    #[error("database error: {0}")]
    Database(String),

    #[error("source resolution too low for any rendition tier")]
    NoActiveTiers,

    /// Every anchor retry produced no playable video, so the session would serve
    /// zero segments and stall the client at loading.
    #[error("no playable video from the requested position")]
    NoPlayableContent,

    #[error("another HLS stream is currently being transcoded")]
    Busy,

    /// The reader table is full of other accounts; retry rather than evict a viewer.
    #[error("too many viewers are attached to this HLS session")]
    ReaderLimitReached,

    #[error("the server is shutting down")]
    ShuttingDown,

    #[error("HLS disk budget is exhausted; try again shortly")]
    StorageBudgetExhausted,

    #[error("HLS session not found: {0}")]
    SessionNotFound(String),

    /// The source could not be statted (or changed while playing); surfaces as a 404
    /// so the client can fall back down the playback ladder.
    #[error("HLS source is unavailable: {0}")]
    SourceUnavailable(String),

    #[error("unsupported encoder: {0}")]
    UnsupportedEncoder(String),

    /// The requested HDR→SDR tone-map needs ffmpeg filters this build lacks.
    #[error("tone mapping is unavailable: {0}")]
    TonemapUnavailable(String),

    /// Item metadata resolution failed; maps to the same status codes as the streaming route.
    #[error(transparent)]
    Stream(#[from] StreamError),

    /// Recording the playback row failed; the session is ended before this surfaces.
    #[error(transparent)]
    Playback(#[from] ServiceError),

    /// The requested burn-in subtitle track does not belong to the item.
    #[error("subtitle track not found: {0}")]
    SubtitleTrackNotFound(String),

    /// The requested track is not an embedded PGS/DVD bitmap subtitle.
    #[error("subtitle track cannot be burned into HLS: {0}")]
    SubtitleUnsupported(String),

    /// The item's source file is marked missing before a burn-in session starts.
    #[error("subtitle source file is missing: {0}")]
    SubtitleFileMissing(String),

    /// A burn-in track was requested but the service was built without a
    /// subtitle service (tests/embedded callers).
    #[error("subtitle burn-in is not configured")]
    SubtitleBurnInUnavailable,

    /// Resolving/materializing the burn-in track failed.
    #[error("subtitle burn-in failed: {0}")]
    SubtitleInternal(String),
}

/// Held by one in-flight HLS segment response; releases the per-session permit
/// and removes the path from the eviction-protected in-flight set on drop.
pub struct SegmentReaderPermit {
    session_id: String,
    file_path: String,
    inflight: Arc<Mutex<HashMap<String, HashMap<String, usize>>>>,
    _permit: OwnedSemaphorePermit,
}

impl Drop for SegmentReaderPermit {
    fn drop(&mut self) {
        let mut inflight = self.inflight.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(files) = inflight.get_mut(&self.session_id) {
            if let Some(count) = files.get_mut(&self.file_path) {
                *count = count.saturating_sub(1);
                if *count == 0 {
                    files.remove(&self.file_path);
                }
            }
            if files.is_empty() {
                inflight.remove(&self.session_id);
            }
        }
    }
}

/// Default transcode-slot count (config `hls.max_concurrent_sessions`). One session
/// is one multi-rendition ffmpeg process, so the conservative default is 1.
const DEFAULT_MAX_CONCURRENT_HLS: usize = 1;

/// How long a spawned transcode gets to write its master playlist or exit, so a dead
/// hardware stage is caught. Returns as soon as the master lands (ffmpeg writes it
/// after the first segment), so a healthy session costs ~one segment; a silent one
/// waits the full window, then the client polls the manifest.
const DEFAULT_STARTUP_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

/// Idle timeout before the transcode is killed and the session dir removed. The player
/// sends a 30s keepalive while open, so this only fires for abandoned players; without
/// it a stuck transcode would hold the slot forever.
const DEFAULT_TEARDOWN_GRACE_SECONDS: u64 = 180;

/// Starts this close to the container duration also get bounded by the real video end:
/// the container can overstate it, and a past-end anchor exits with zero segments.
const NEAR_END_ANCHOR_GUARD_S: f64 = 600.0;

/// Minimum content a near-end session must leave after its start (mirrors the web
/// player's far-seek cap).
const END_RUNWAY_S: f64 = 1.0;

/// Effective anchor for a session start. The probed duration is the container duration,
/// which can overstate the video end; an anchor in that gap makes ffmpeg exit with zero
/// segments. A start within `NEAR_END_ANCHOR_GUARD_S` is therefore bounded by the real
/// video end minus `END_RUNWAY_S`; a missing video end falls back to the container clamp.
fn clamp_session_start(start: f64, probed_duration: f64, video_end: Option<f64>) -> f64 {
    let mut capped = start.min(probed_duration);
    if start >= probed_duration - NEAR_END_ANCHOR_GUARD_S
        && let Some(video_end) = video_end
    {
        capped = capped.min((video_end - END_RUNWAY_S).max(0.0));
    }
    capped
}

/// Absolute start bound: a pathological value like 1e308 would build a huge `-ss` arg.
const MAX_HLS_START_SECONDS: f64 = 10.0 * 365.25 * 24.0 * 3600.0;

/// Clamp a start to the absolute max, then to the container/video end (see `clamp_session_start`).
async fn resolve_requested_start(file_path: &Path, duration_seconds: f64, requested: f64) -> f64 {
    let start_seconds = requested.min(MAX_HLS_START_SECONDS);
    if duration_seconds > 0.0 {
        let video_end = if start_seconds >= duration_seconds - NEAR_END_ANCHOR_GUARD_S {
            probe::video_stream_duration(file_path).await
        } else {
            None
        };
        clamp_session_start(start_seconds, duration_seconds, video_end)
    } else {
        start_seconds
    }
}

/// Back-off step for the zero-content retry: a dead anchor is pulled back by this much and respawned.
const ANCHOR_BACKOFF_S: f64 = 10.0;

/// Back-offs before the anchor is kept as-is (an anchor at 0 producing nothing is a broken source).
const MAX_ANCHOR_BACKOFFS: u32 = 6;

/// How long a paused player may go without a segment request before its transcode is SIGSTOPped.
const DEFAULT_PAUSE_GRACE_SECONDS: u64 = 20;

/// Source audio codecs the ladder copies instead of re-encoding. Empty by default:
/// ac3/eac3 passthrough is unplayable on desktop Chrome, so it stays opt-in for
/// clients that can carry it.
fn default_hls_audio_passthrough_codecs() -> Vec<String> {
    Vec::new()
}

const IDLE_CHECK_INTERVAL: std::time::Duration = std::time::Duration::from_secs(30);

/// Pause-watchdog tick; finer than the idle check because a 20s grace needs a ~5s tick.
const PAUSE_CHECK_INTERVAL: std::time::Duration = std::time::Duration::from_secs(5);

/// Budget-eviction tick while a byte budget or lookahead limit is configured.
const BUDGET_CHECK_INTERVAL: std::time::Duration = std::time::Duration::from_secs(1);

/// Default stall timeout; a generous value so a slow healthy encoder is never
/// mistaken for a wedged producer.
const DEFAULT_PRODUCER_STALL_TIMEOUT_SECONDS: u64 = 300;

/// Default bounded wait for a streaming slot before failing with `Busy`;
/// config `streaming.acquire_timeout_seconds` overrides it at wiring time.
const DEFAULT_SESSION_SLOT_WAIT: std::time::Duration = std::time::Duration::from_secs(15);

/// Grant re-check window: the only DB touch on the serving path runs at most once per
/// window, not once per segment/playlist request.
const GRANT_RECHECK_INTERVAL: std::time::Duration = std::time::Duration::from_secs(30);

/// How long a resuming session waits to re-acquire the slot; each tick retries while
/// the client's fragment loader does the same.
const RESUME_SLOT_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

/// Last-reader grace tick, finer than the pause tick so an explicit disconnect is reaped promptly.
const READER_CHECK_INTERVAL: std::time::Duration = std::time::Duration::from_secs(1);

/// How long a session with zero readers survives, covering an explicit DELETE and a
/// same-client re-attach.
const DEFAULT_LAST_READER_GRACE_SECONDS: u64 = 3;

/// Source re-stat interval, short enough that a vanished mount fails playback quickly.
const SOURCE_CHECK_INTERVAL: std::time::Duration = std::time::Duration::from_secs(5);

/// Per-session segment reads in flight. hls.js uses one loader plus a prefetch probe,
/// so the cap only stops a stuck or malicious client.
const MAX_SEGMENT_READERS_PER_SESSION: usize = 4;

/// How long a segment write may go undrained before the body is aborted; a healthy
/// client drains far faster.
const DEFAULT_SEGMENT_STALL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Abort {
    Idle,
    Cancelled,
    LastReader,
    SourceLost,
    /// The producer made neither output-file nor CPU progress for the stall timeout.
    Stalled,
    /// Shutting down: stop the producer without spending the budget unlinking a cache dir.
    Shutdown,
}

/// Take a registry mutex, recovering a poisoned guard: every critical section here is
/// synchronous and in-memory, so a panic cannot leave the map half mutated, and
/// recovering keeps later sessions working. No guard may cross an `.await`
/// (`clippy::await_holding_lock` enforces it).
fn lock_unpoisoned<T>(map: &Mutex<T>) -> MutexGuard<'_, T> {
    map.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A live session's registry entry, keyed by session id; `end_session` flips `cancel`
/// to stop the transcode and release its slot immediately.
struct SessionEntry {
    /// Used by the trickplay politeness gate to let the watched item's preview generate.
    /// deferring everything else.
    item_id: ItemId,
    /// Transcode finished; the entry lingers only for serving/ownership checks, so it
    /// must not count as active playback.
    completed: bool,
    /// A ffmpeg process is running and this entry's task owns its teardown; completed
    /// and test entries tear down synchronously.
    producer_live: bool,
    /// Producer-sharing identity; `None` only for test entries. A second start on the
    /// same key attaches instead of spawning.
    share_key: Option<SessionShareKey>,
    /// Active tiers, replayed to a client attaching to an existing producer.
    tiers: Vec<RenditionTier>,
    /// Delivered dynamic range of this producer (returned when another client attaches).
    delivered_mode: String,
    readers: lifecycle::ReaderTable,
    user_id: String,
    /// Re-checked against the user's grants on every serve, so a revoked grant cuts the session off.
    library_id: LibraryId,
    /// Party this session serves. Party presence supersedes the idle watchdog for the
    /// session's whole life and admits any current participant.
    party_id: Option<PartyId>,
    /// Share token this session serves; the API layer re-validates it on every request,
    /// so revocation cuts playback off. Mutually exclusive with `party_id`.
    guest_token: Option<String>,
    /// Registration time for the diagnostics view; nothing in the lifecycle reads it.
    started_at: std::time::Instant,
    /// Segments served, a plain in-memory counter on the hot path.
    segments_served: u64,
    cancel: watch::Sender<bool>,
    /// The transcode's pid: the pause watchdog SIGSTOPs it and serving SIGCONTs it;
    /// `None` once finished.
    transcode_pid: Option<u32>,
    /// SIGSTOPped by the pause watchdog. A suspended session releases its transcode slot
    /// — a paused tab must not pin the single global slot — and re-acquires it before
    /// SIGCONT on the next `.ts` request.
    paused: bool,
    /// Last `.ts` request; playlist polls never touch it, so a paused hls.js client still
    /// gets suspended.
    last_segment_request: std::time::Instant,
    /// Per requester, last requested segment end (seconds relative to the session
    /// anchor). The furthest-behind value protects readers and drives pacing/eviction.
    reader_positions: HashMap<String, f64>,
    /// Suspended because the encoded lead exceeded `lookahead_limit`; permits stay held.
    pace_paused: bool,
    /// Suspended because the per-session byte budget has no evictable segments left;
    /// permits stay held.
    budget_paused: bool,
    /// Per requesting user, because the re-check is per-user: one party member's fresh
    /// check must not mask another's revoked grant. Empty = the first request does a real
    /// check.
    last_grant_check: HashMap<String, std::time::Instant>,
}

impl SessionEntry {
    /// Whether `user_id` is attached to this producer (the serving gate admits readers,
    /// not just the owner).
    fn has_reader(&self, user_id: &str) -> bool {
        self.readers.has_user(user_id)
    }
}

/// Burn-in overlays bitmap subtitle frames on CPU frames, so a session with
/// burn-in keeps the resolved hardware encoder on its CPU-chain/upload path
/// rather than the full-GPU VAAPI ladder. Non-burn-in sessions keep whichever
/// ladder shape the service resolved.
fn encoder_for_burn_in(encoder: LadderEncoder, burn_in: Option<hls::HlsBurnIn>) -> LadderEncoder {
    if burn_in.is_some() {
        encoder.without_gpu_ladder()
    } else {
        encoder
    }
}

/// Map a subtitle-service failure on the HLS burn-in path to the HLS error surface.
fn map_subtitle_burn_error(e: crate::services::SubtitleServiceError) -> HlsServiceError {
    use crate::services::SubtitleServiceError;
    match e {
        SubtitleServiceError::TrackNotFound(id) => HlsServiceError::SubtitleTrackNotFound(id),
        SubtitleServiceError::UnsupportedFormat(format) => {
            HlsServiceError::SubtitleUnsupported(format)
        }
        SubtitleServiceError::ItemNotFound(id) => HlsServiceError::ItemNotFound(id),
        SubtitleServiceError::FileMissing(id) => HlsServiceError::SubtitleFileMissing(id),
        other => HlsServiceError::SubtitleInternal(other.to_string()),
    }
}

/// Optional HLS lifecycle supervisor limits from `[hls]` and `[streaming]`.
/// Named fields keep the two byte budgets from being transposed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HlsSupervisorLimits {
    pub lookahead_limit_seconds: u64,
    pub max_session_bytes: u64,
    pub max_cache_bytes: u64,
    pub seek_back_grace_seconds: u64,
    pub producer_stall_timeout_seconds: u64,
}

/// Map the optional probe row to its audio meaning: a missing row is unknown,
/// while a row with no audio codec is a completed probe that found no audio.
fn audio_probe_for(
    tech_info: Option<&technical_info::MediaTechnicalInfo>,
) -> hls::HlsAudioProbe<'_> {
    match tech_info {
        None => hls::HlsAudioProbe::Unknown,
        Some(info) => match info.audio_codec.as_deref() {
            Some(codec) => hls::HlsAudioProbe::Codec(codec),
            None => hls::HlsAudioProbe::NoAudio,
        },
    }
}

/// Per-session start options (a parameter object instead of a growing argument list).
#[derive(Debug, Clone, Default)]
pub struct HlsSessionOptions {
    pub audio_index: Option<i64>,
    /// Where the lazy transcode begins; the playlist window starts there, so seeking
    /// before it needs a new session.
    pub start_seconds: f64,
    /// Client identity: a new session cancels that client's previous one but never other
    /// tabs/devices.
    pub client_id: Option<String>,
    /// Marks the session party-owned (set only by `PartyService`): party presence
    /// supersedes the idle watchdog and admits any participant.
    pub party_id: Option<PartyId>,
    /// Key for the per-user permit; `None` = the owner's id. Parties pass a party-scoped
    /// key so the room's stream is not the starter's.
    pub per_user_permit_key: Option<String>,
    /// Optional embedded bitmap subtitle track to burn into the transcoded video.
    pub subtitle_track_id: Option<SubtitleId>,
    /// Explicit HDR/10-bit opt-in from the client (default SDR tone-mapped).
    pub hdr: bool,
}

/// HLS adaptive-bitrate streaming: owns the cache dir, TTL policy, and encoder.
/// Session directories are created under `cache_dir` with UUID names.
#[derive(Clone)]
pub struct HlsService {
    cache_dir: PathBuf,
    segment_ttl: Duration,
    semaphore: Arc<Semaphore>,
    max_concurrent: usize,
    /// Per-user cap: one user's tabs must not hold every transcode slot.
    max_per_user: usize,
    /// One semaphore per user, held as long as the global permit. `std::sync::Mutex`
    /// because it is only ever lookup/insert, never across an await.
    per_user: Arc<Mutex<HashMap<String, Arc<Semaphore>>>>,
    /// Resolved encoder for the ladder, including its device flags.
    encoder: LadderEncoder,
    /// Resolved HDR/10-bit hardware encoder for explicit HDR requests, if any.
    hdr_encoder: Option<LadderEncoder>,
    /// Config `streaming.tonemap_enabled`.
    tonemap_enabled: bool,
    /// Whether the CPU zscale/tonemap filters probed available at startup.
    tonemap_filters_available: bool,
    /// Config `hls.pause_grace_seconds`.
    pause_grace: Duration,
    /// Config `hls.teardown_grace_seconds`.
    teardown_grace: Duration,
    /// Sessions by id. Completed entries linger for serving/ownership checks, so
    /// `active_sessions`/`is_item_active` count only live ones. The std mutex is only
    /// held for synchronous lookup/insert, never across an await.
    sessions: Arc<Mutex<HashMap<String, SessionEntry>>>,
    /// Per-share-key creation locks: two clients starting the same stream serialise so
    /// exactly one spawns and the other attaches. The inner tokio mutex IS held across
    /// the spawn's awaits; the outer std mutex is lookup-only.
    creation_locks: Arc<Mutex<HashMap<SessionShareKey, Arc<AsyncMutex<()>>>>>,
    /// Per-session segment-reader permits, bounding concurrent segment bodies.
    segment_readers: Arc<Mutex<HashMap<String, Arc<Semaphore>>>>,
    /// Segment files currently being streamed, so eviction never unlinks an
    /// in-flight body.
    inflight_segments: Arc<Mutex<HashMap<String, HashMap<String, usize>>>>,
    /// Serialises per-session/global eviction decisions.
    budget_lock: Arc<AsyncMutex<()>>,
    /// Config `hls.lookahead_limit_seconds`; `None` = disabled.
    lookahead_limit: Option<Duration>,
    /// Config `hls.max_session_bytes`; `0` = disabled.
    max_session_bytes: u64,
    /// Config `hls.max_cache_bytes`; `0` = disabled.
    max_cache_bytes: u64,
    /// Config `hls.seek_back_grace_seconds`; `0` = no extra retention floor.
    seek_back_grace: Duration,
    /// Config `streaming.producer_stall_timeout_seconds`.
    producer_stall_timeout: Duration,
    /// Config `streaming.acquire_timeout_seconds` (initial slot acquisition).
    session_slot_wait: Duration,
    /// Config `streaming.startup_timeout_seconds`.
    startup_wait: Duration,
    last_reader_grace: Duration,
    source_check_interval: Duration,
    segment_stall_timeout: Duration,
    /// Party rooms; `None` (tests/embedded) keeps single-owner semantics, while the
    /// binary wires the shared registry.
    party_registry: Option<PartyRegistry>,
    /// Codecs the ladder copies instead of transcoding. Empty by default: ac3/eac3
    /// passthrough is unplayable on desktop Chrome.
    audio_passthrough_codecs: Vec<String>,
    /// Whether AV1 sources may run the full-GPU ladder; false when the boot decode
    /// probe proved the device cannot hw-decode AV1.
    av1_gpu_ladder: bool,
    /// Root shutdown signal + task registry, so session tasks stop their producer and
    /// are awaited by the binary. `None` for embedded callers and tests.
    shutdown: Option<crate::shutdown::ShutdownCoordinator>,
    /// Resolves burn-in subtitle tracks. `None` for callers that never pass
    /// `subtitle_track_id` (tests/embedded); requesting one then fails cleanly.
    subtitle_service: Option<SubtitleService>,
}

impl HlsService {
    /// Create a service with software encoding, `max_concurrent` sessions, and a
    /// per-user cap. Each session is one ffmpeg process for the whole ladder.
    pub fn new(
        cache_dir: PathBuf,
        segment_ttl_seconds: u64,
        max_concurrent: usize,
        max_sessions_per_user: usize,
    ) -> Self {
        // Clamp like config validation does, for non-config callers (tests, embedded).
        let max_concurrent = max_concurrent.clamp(DEFAULT_MAX_CONCURRENT_HLS, 64);
        let max_per_user = max_sessions_per_user.clamp(1, 64);
        // Canonical base so the serving route's traversal guard can compare without
        // re-realpath'ing per request. Creating it first (idempotent) means a hardcoded
        // `./data/hls` still yields a working canonical base.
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
            hdr_encoder: None,
            tonemap_enabled: true,
            tonemap_filters_available: true,
            pause_grace: Duration::from_secs(DEFAULT_PAUSE_GRACE_SECONDS),
            teardown_grace: Duration::from_secs(DEFAULT_TEARDOWN_GRACE_SECONDS),
            sessions: Arc::new(Mutex::new(HashMap::new())),
            creation_locks: Arc::new(Mutex::new(HashMap::new())),
            segment_readers: Arc::new(Mutex::new(HashMap::new())),
            inflight_segments: Arc::new(Mutex::new(HashMap::new())),
            budget_lock: Arc::new(AsyncMutex::new(())),
            lookahead_limit: None,
            max_session_bytes: 0,
            max_cache_bytes: 0,
            seek_back_grace: Duration::ZERO,
            producer_stall_timeout: Duration::from_secs(DEFAULT_PRODUCER_STALL_TIMEOUT_SECONDS),
            session_slot_wait: DEFAULT_SESSION_SLOT_WAIT,
            startup_wait: DEFAULT_STARTUP_WAIT,
            last_reader_grace: Duration::from_secs(DEFAULT_LAST_READER_GRACE_SECONDS),
            source_check_interval: SOURCE_CHECK_INTERVAL,
            segment_stall_timeout: DEFAULT_SEGMENT_STALL_TIMEOUT,
            party_registry: None,
            audio_passthrough_codecs: default_hls_audio_passthrough_codecs(),
            av1_gpu_ladder: true,
            shutdown: None,
            subtitle_service: None,
        }
    }

    /// Attach the shutdown coordinator: session tasks stop their producers within a
    /// bounded grace and are awaited before the write actor stops.
    pub fn with_shutdown(mut self, coordinator: crate::shutdown::ShutdownCoordinator) -> Self {
        self.shutdown = Some(coordinator);
        self
    }

    /// Attach the subtitle service so sessions can burn an embedded bitmap
    /// subtitle track into the video.
    pub fn with_subtitle_service(mut self, service: SubtitleService) -> Self {
        self.subtitle_service = Some(service);
        self
    }

    /// Whether AV1 sources may use the full-GPU ladder; the binary passes the boot
    /// decode probe's verdict, and the default is true for non-wired callers.
    pub fn with_av1_gpu_ladder(mut self, on: bool) -> Self {
        self.av1_gpu_ladder = on;
        self
    }

    /// Replace the passthrough whitelist from config `hls.audio_passthrough_codecs`;
    /// empty by default because Chrome MSE cannot play ac3/eac3.
    pub fn with_audio_passthrough(mut self, codecs: Vec<String>) -> Self {
        self.audio_passthrough_codecs = codecs;
        self
    }

    /// Override the pause and teardown graces from config `[hls]` (defaults 20s / 180s).
    pub fn with_grace_periods(
        mut self,
        pause_grace_seconds: u64,
        teardown_grace_seconds: u64,
    ) -> Self {
        self.pause_grace = Duration::from_secs(pause_grace_seconds);
        self.teardown_grace = Duration::from_secs(teardown_grace_seconds);
        self
    }

    /// Configure the optional lifecycle supervisor knobs from `[hls]` and
    /// `[streaming]`. Zero values keep their feature disabled (lookahead, byte
    /// budgets, extra seek-back floor); the stall timeout always has a positive
    /// value.
    pub fn with_supervisor_limits(mut self, limits: HlsSupervisorLimits) -> Self {
        self.lookahead_limit = (limits.lookahead_limit_seconds > 0)
            .then(|| Duration::from_secs(limits.lookahead_limit_seconds));
        self.max_session_bytes = limits.max_session_bytes;
        self.max_cache_bytes = limits.max_cache_bytes;
        self.seek_back_grace = Duration::from_secs(limits.seek_back_grace_seconds);
        if limits.producer_stall_timeout_seconds > 0 {
            self.producer_stall_timeout =
                Duration::from_secs(limits.producer_stall_timeout_seconds);
        }
        self
    }

    /// Configure the shared `[streaming]` lifecycle deadlines.
    pub fn with_streaming_timeouts(
        mut self,
        acquire_timeout: Duration,
        startup_timeout: Duration,
    ) -> Self {
        if !acquire_timeout.is_zero() {
            self.session_slot_wait = acquire_timeout;
        }
        if !startup_timeout.is_zero() {
            self.startup_wait = startup_timeout;
        }
        self
    }

    /// Override the zero-reader grace and source re-fingerprint interval (defaults 3s / 5s).
    pub fn with_lifecycle_guards(
        mut self,
        last_reader_grace: Duration,
        source_check_interval: Duration,
    ) -> Self {
        self.last_reader_grace = last_reader_grace;
        self.source_check_interval = source_check_interval;
        self
    }

    /// How long a segment body may go undrained before the response is aborted.
    pub fn segment_stall_timeout(&self) -> Duration {
        self.segment_stall_timeout
    }

    pub fn with_segment_stall_timeout(mut self, timeout: Duration) -> Self {
        self.segment_stall_timeout = timeout;
        self
    }

    /// Attach the party registry so party sessions can resolve membership; `None` keeps
    /// single-owner serving.
    pub fn with_party_registry(mut self, registry: PartyRegistry) -> Self {
        self.party_registry = Some(registry);
        self
    }

    /// Keep VAAPI frames on the GPU end-to-end (`scale_vaapi`, no download round-trip).
    /// Only affects VAAPI; a failed GPU ladder falls back to the CPU chain, then software.
    /// Config `hls.full_gpu_ladder`.
    pub fn with_gpu_ladder(mut self, on: bool) -> Self {
        self.encoder = self.encoder.with_gpu_ladder(on);
        self
    }

    /// Select the ladder's video encoder from a resolved hardware profile.
    pub fn with_encoder(mut self, encoder: LadderEncoder) -> Self {
        self.encoder = encoder;
        self
    }

    /// Select the HDR/10-bit hardware encoder for explicit HDR requests.
    pub fn with_hdr_encoder(mut self, encoder: Option<LadderEncoder>) -> Self {
        self.hdr_encoder = encoder;
        self
    }

    /// Configure `streaming.tonemap_enabled` and whether the CPU zscale/tonemap
    /// filters probed available at startup.
    pub fn with_tonemap(mut self, enabled: bool, filters_available: bool) -> Self {
        self.tonemap_enabled = enabled;
        self.tonemap_filters_available = filters_available;
        self
    }

    /// Whether this service can offer an explicit HDR/10-bit output.
    pub fn hdr_output_available(&self) -> bool {
        self.tonemap_enabled
            && self
                .hdr_encoder
                .as_ref()
                .is_some_and(LadderEncoder::ten_bit_capable)
    }

    /// Best available HDR output codec label, when any.
    pub fn hdr_output_codec(&self) -> Option<&'static str> {
        self.hdr_encoder
            .as_ref()
            .filter(|encoder| encoder.ten_bit_capable())
            .map(|encoder| encoder.codec.label())
    }

    /// Use the default H.264 NVENC encoder, for tests that want the hardware path.
    pub fn with_nvenc(mut self) -> Self {
        use crate::config::HardwareAccelSelection;
        self.encoder = mariner_media::hardware::h264_encoder(&HardwareAccelSelection {
            enabled: true,
            device: "nvenc:0".into(),
        });
        self
    }

    pub fn cache_dir(&self) -> &Path {
        &self.cache_dir
    }

    pub fn segment_ttl(&self) -> Duration {
        self.segment_ttl
    }

    pub fn max_concurrent(&self) -> usize {
        self.max_concurrent
    }

    pub fn max_per_user(&self) -> usize {
        self.max_per_user
    }

    /// How many sessions are LIVE, for the trickplay politeness gate. Completed entries
    /// are excluded (playback is over), and `try_lock` contention simply reports none,
    /// which lets generation proceed either way.
    /// (the pool is bounded and non-blocking either way).
    pub fn active_sessions(&self) -> usize {
        self.sessions
            .try_lock()
            .map(|s| s.values().filter(|entry| !entry.completed).count())
            .unwrap_or(0)
    }

    /// Whether a LIVE session is transcoding this item; the trickplay gate runs this
    /// item's generation and defers every other.
    pub fn is_item_active(&self, item_id: &ItemId) -> bool {
        self.sessions
            .try_lock()
            .map(|s| {
                s.values()
                    .any(|entry| !entry.completed && entry.item_id == *item_id)
            })
            .unwrap_or(false)
    }

    /// Acquire one of the user's permits, waiting the same bounded `SESSION_SLOT_WAIT`
    /// as the global slot.
    async fn acquire_per_user(
        &self,
        permit_key: &str,
    ) -> Result<OwnedSemaphorePermit, HlsServiceError> {
        let semaphore = self.per_user_semaphore(permit_key);
        tokio::time::timeout(self.session_slot_wait, semaphore.acquire_owned())
            .await
            .map_err(|_| HlsServiceError::Busy)?
            .map_err(|_| HlsError::SpawnError("HLS per-user semaphore closed".into()).into())
    }

    /// The per-user semaphore (created on first use), shared with the session task's
    /// resume path. The std map lock covers only lookup/insert.
    fn per_user_semaphore(&self, permit_key: &str) -> Arc<Semaphore> {
        let mut map = lock_unpoisoned(&self.per_user);
        map.entry(permit_key.to_string())
            .or_insert_with(|| Arc::new(Semaphore::new(self.max_per_user)))
            .clone()
    }

    /// Drop a party's permit entry. The map otherwise never prunes (see `cleanup_expired`),
    /// and party entries would outlive their room. The caller holds the room's session-op
    /// lock, so no acquire for the key can be in flight; a suspended task releasing on the
    /// orphaned semaphore is harmless.
    pub async fn prune_party_permit(&self, party_id: &PartyId) {
        let mut map = lock_unpoisoned(&self.per_user);
        map.remove(&party_permit_key(party_id));
    }

    /// Start a transcoding session: resolve technical info, filter the ladder to the
    /// source height, pick the encoder, create the session dir, spawn ffmpeg. Returns the
    /// session info and the EFFECTIVE start offset (backed off when the anchor was past the
    /// video end). The handle must not be awaited; it is registered for lifecycle management.
    pub async fn start_session(
        &self,
        pool: &sqlx::SqlitePool,
        item_id: ItemId,
        file_path: &Path,
        restriction: Option<&ContentRestriction>,
        owner: HlsSessionOwner,
        options: HlsSessionOptions,
    ) -> Result<(HlsSessionInfo, f64), HlsServiceError> {
        // Refuse new work once shutdown began: the producer would only be torn down again.
        if self
            .shutdown
            .as_ref()
            .is_some_and(crate::shutdown::ShutdownCoordinator::is_shutting_down)
        {
            return Err(HlsServiceError::ShuttingDown);
        }
        assert_item_viewable(pool, restriction, item_id.clone())
            .await
            .map_err(|e| match e {
                ModelError::MediaItemNotFound(_) => HlsServiceError::ItemNotFound(e.to_string()),
                other => HlsServiceError::Database(other.to_string()),
            })?;

        let mut tech_info = technical_info::find_optional_by_media_item_id(pool, item_id.clone())
            .await
            .map_err(|e| HlsServiceError::Database(e.to_string()))?;
        StreamService::select_audio(
            pool,
            &item_id,
            file_path,
            &mut tech_info,
            options.audio_index,
        )
        .await?;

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

        // Tiers that fit the source height, or one passthrough tier at source resolution
        // when it is below the ladder floor.
        let tiers = hls::resolve_tiers(source_width, source_height);
        if tiers.is_empty() {
            return Err(HlsServiceError::NoActiveTiers);
        }

        // Encoder from the configured `[hardware]` profile; the spawn path re-checks
        // because a hardware encoder can die at startup.
        let sw_video_enc: &str = video_encoder_for("h264")
            .ok_or_else(|| HlsServiceError::UnsupportedEncoder("h264".into()))?;
        let codec = tech_info.as_ref().and_then(|t| t.video_codec.as_deref());
        let source_color = from_tech_info(tech_info.as_ref());
        let hdr_encoder = self
            .hdr_encoder
            .as_ref()
            .filter(|encoder| encoder.ten_bit_capable())
            .cloned();
        let mut color_plan = ColorPlan::for_source(
            self.tonemap_enabled,
            options.hdr,
            hdr_encoder.is_some(),
            &source_color,
        );
        if color_plan.tone_maps() && !self.tonemap_filters_available {
            return Err(HlsServiceError::TonemapUnavailable(
                "ffmpeg is missing the zscale/tonemap filters".to_owned(),
            ));
        }
        let mut encoder = if color_plan.is_ten_bit() {
            hdr_encoder.unwrap_or_else(|| self.encoder.clone())
        } else {
            self.encoder.clone()
        };
        // Effective ladder shape for the source codec: GPU only for VAAPI-decodable codecs,
        // and AV1 only when the device can hw-decode it.
        encoder = hls::resolve_session_encoder(encoder, codec, self.av1_gpu_ladder);

        // Resolve an optional bitmap subtitle burn-in before the session key so
        // burned and unburned producers (and different tracks) never share.
        let burn_in = match &options.subtitle_track_id {
            Some(track_id) => {
                let subtitles = self
                    .subtitle_service
                    .as_ref()
                    .ok_or(HlsServiceError::SubtitleBurnInUnavailable)?;
                let resolved = subtitles
                    .resolve_burn_in(item_id.clone(), track_id.clone())
                    .await
                    .map_err(map_subtitle_burn_error)?;
                match resolved {
                    SubtitleBurnIn::EmbeddedBitmap { stream_index } => Some((
                        track_id.clone(),
                        hls::HlsBurnIn::EmbeddedBitmap { stream_index },
                    )),
                    SubtitleBurnIn::Text(_) => {
                        return Err(HlsServiceError::SubtitleUnsupported(
                            "text subtitles are served as WebVTT, not burned into HLS".to_owned(),
                        ));
                    }
                }
            }
            None => None,
        };
        let burn_in_stream = burn_in.as_ref().map(|(_, burn)| *burn);
        // Bitmap overlay runs on CPU frames; the full-GPU VAAPI ladder
        // (scale_vaapi on VAAPI surfaces) cannot host it. Keep the encoder
        // mechanism and its CPU-chain/upload path instead.
        encoder = encoder_for_burn_in(encoder, burn_in_stream);
        // Tone mapping/HDR passthrough run on CPU frames (and upload to surface
        // encoders), so the VAAPI full-GPU ladder never hosts them.
        if color_plan != ColorPlan::LegacySdr {
            encoder = encoder.without_gpu_ladder();
        }

        // AAC by default; copy the source bitstream when its codec is in the whitelist
        // (empty by default — Chrome cannot play ac3/eac3 in TS MSE).
        let audio_enc = audio_encoder_for("aac")
            .ok_or_else(|| HlsServiceError::UnsupportedEncoder("aac".into()))?;
        let audio_mode = hls::audio_mode_for(
            match audio_probe_for(tech_info.as_ref()) {
                hls::HlsAudioProbe::NoAudio if options.audio_index.is_some() => {
                    hls::HlsAudioProbe::Unknown
                }
                probe => probe,
            },
            &self.audio_passthrough_codecs,
            audio_enc,
        );
        // ADTS cannot carry >7 channels (Atmos 5.1.2/7.1.4), so cap the re-encode at 5.1
        // or ffmpeg dies at startup.
        let audio_channels = tech_info.as_ref().and_then(|t| t.audio_channels);

        // Identify the producer this start would share: source revision, anchor, ladder,
        // audio/codec handling, and sharing scope (never across trust boundaries).
        let source = SourceIdentity::read(file_path).await.ok_or_else(|| {
            HlsServiceError::SourceUnavailable(format!(
                "cannot stat HLS source {}",
                file_path.display()
            ))
        })?;
        let scope = if let Some(party_id) = options.party_id.clone() {
            ShareScope::Party(party_id)
        } else if let Some(token) = owner.guest_token() {
            ShareScope::Guest(token.to_string())
        } else {
            ShareScope::Solo
        };
        let make_share_key = |encoder_codec, color: &ColorPlan| {
            let mut key = SessionShareKey::new(
                scope.clone(),
                item_id.clone(),
                source,
                options.start_seconds,
                &tiers,
                audio_mode,
                encoder_codec,
                color,
                options.subtitle_track_id.clone(),
            );
            key.audio_index = options.audio_index;
            key
        };
        let mut share_key = make_share_key(encoder.codec, &color_plan);
        let owner_key = owner.owner_key();
        let reader = reader_key(&owner_key, options.client_id.as_deref());

        // Serialise creation per share key: the first caller spawns, the second attaches.
        // The guard is owned so the HDR→SDR fallback can re-key it to the final target.
        let mut _creation_guard = self.creation_lock(&share_key).lock_owned().await;

        // A new session replaces the same client's previous producer (quick back/forward
        // navigation): detach this reader from its other share keys so the old producer's
        // refcount can drop. Other tabs/devices are untouched.
        self.detach_client_from_previous_sessions(&reader, &share_key)
            .await;

        // Attach to a live producer with the same key instead of spawning a second ffmpeg.
        if let Some(info) = self
            .try_attach_session(&share_key, &reader, &owner_key)
            .await?
        {
            let readers = self.session_reader_count(&info.session_id).await;
            tracing::info!(
                session_id = %info.session_id,
                readers,
                "HLS client attached to an existing session"
            );
            return Ok((info, options.start_seconds));
        }

        // The global cache budget must have room before spawning new work. Run the
        // eviction pass first so idle/completed dirs can make room.
        self.enforce_budgets().await;
        if self.max_cache_bytes > 0
            && supervisor::cache_root_bytes(&self.cache_dir).await >= self.max_cache_bytes
        {
            return Err(HlsServiceError::StorageBudgetExhausted);
        }

        // Per-user cap first (stricter). The same-client session was just cancelled, so its
        // permit frees within the wait. Party sessions key on the party and guests on the
        // token, never on a member's personal cap.
        let permit_key = options
            .per_user_permit_key
            .clone()
            .unwrap_or_else(|| owner.owner_key());
        let user_permit = self.acquire_per_user(&permit_key).await?;

        let permit = match tokio::time::timeout(
            self.session_slot_wait,
            self.semaphore.clone().acquire_owned(),
        )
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

        // A hardware ladder can fail at spawn even when startup detection
        // listed it, so try GPU ladder → CPU chain → software in a fresh
        // session dir; a clean exit that already wrote the master playlist is
        // not a failure, and an anchor past the playable video is backed off.
        let mut effective_start = options.start_seconds;
        let mut anchor_backoffs_left = MAX_ANCHOR_BACKOFFS;
        let mut active_encoder = encoder.clone();
        let mut fell_back_to_software = false;
        let mut hdr_fell_back_to_sdr = false;
        let mut handle = loop {
            // Fresh binding per iteration; the outer `handle` is declared by this loop.
            let mut handle = hls::start_hls_transcode_with_color(
                file_path,
                &session_dir,
                &tiers,
                &active_encoder,
                audio_mode,
                effective_start,
                audio_channels,
                options.audio_index,
                burn_in_stream,
                &color_plan,
            )
            .await?;

            // One bounded wait covers both signals: an exit means a startup failure (or a
            // finished tail), a written master means real output. The master returns the
            // wait immediately, so a healthy start is fast.
            let mut startup = hls::wait_for_startup(
                &mut handle,
                &session_dir.join("master.m3u8"),
                self.startup_wait,
            )
            .await
            .map_err(|e| HlsServiceError::Hls(hls::HlsError::IoError(e.to_string())))?;

            // An HDR hardware encoder that fails at startup falls back to the
            // SDR path (tone-mapped for HDR sources) instead of failing playback.
            if color_plan.is_ten_bit()
                && !hdr_fell_back_to_sdr
                && startup == hls::StartupState::Exited
            {
                let exit_code = handle.try_wait().ok().flatten();
                let exit_success = exit_code.is_some_and(|s| s.success());
                if hls::should_fallback_on_fast_exit(exit_success) {
                    let stderr = handle.stderr_tail_settled(STDERR_SETTLE_TIMEOUT).await;
                    tracing::warn!(
                        session_id = %session_id,
                        exit_code = ?exit_code,
                        stderr = %stderr,
                        "HDR ladder failed at startup; falling back to SDR"
                    );
                    drop(handle);
                    if let Err(e) = tokio::fs::remove_dir_all(&session_dir).await {
                        tracing::warn!(
                            session_id = %session_id,
                            error = %e,
                            "failed to clean up failed HDR HLS session dir"
                        );
                    }
                    session_dir = hls::create_session_dir(&self.cache_dir).await?;
                    session_id = session_dir
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("unknown")
                        .to_string();
                    color_plan =
                        ColorPlan::for_source(self.tonemap_enabled, false, false, &source_color);
                    if color_plan.tone_maps() && !self.tonemap_filters_available {
                        return Err(HlsServiceError::TonemapUnavailable(
                            "ffmpeg is missing the zscale/tonemap filters".to_owned(),
                        ));
                    }
                    let mut sdr_encoder = hls::resolve_session_encoder(
                        self.encoder.clone(),
                        codec,
                        self.av1_gpu_ladder,
                    );
                    if color_plan != ColorPlan::LegacySdr || burn_in_stream.is_some() {
                        sdr_encoder = sdr_encoder.without_gpu_ladder();
                    }
                    active_encoder = sdr_encoder;
                    fell_back_to_software = active_encoder.name == sw_video_enc;
                    hdr_fell_back_to_sdr = true;
                    // The delivered plan is now SDR: re-key under the final
                    // codec/color shape so matching SDR callers attach instead
                    // of spawning a second producer against the one-session cap.
                    let final_key = make_share_key(active_encoder.codec, &color_plan);
                    if final_key != share_key {
                        let new_guard = self.creation_lock(&final_key).lock_owned().await;
                        self.detach_client_from_previous_sessions(&reader, &final_key)
                            .await;
                        if let Some(info) = self
                            .try_attach_session(&final_key, &reader, &owner_key)
                            .await?
                        {
                            let _ = tokio::fs::remove_dir_all(&session_dir).await;
                            return Ok((info, effective_start));
                        }
                        drop(_creation_guard);
                        _creation_guard = new_guard;
                        share_key = final_key;
                    }
                    continue;
                }
            }
            let encoder_fallbacks = if color_plan.is_ten_bit() {
                Vec::new()
            } else {
                hls::session_fallbacks(&active_encoder, codec, sw_video_enc)
            };
            for next in encoder_fallbacks {
                if startup != hls::StartupState::Exited {
                    break; // the current stage is healthy (or still starting) — done
                }
                let exit_code = handle.try_wait().ok().flatten();
                let exit_success = exit_code.is_some_and(|s| s.success());
                // Only a NON-ZERO fast exit cascades the ladder. A clean exit with a master
                // is a finished tail (keep it); without one it is the dead-anchor shape,
                // handled by the anchor check. Cascading that would strand the session on
                // the last (software) stage.
                if !hls::should_fallback_on_fast_exit(exit_success) {
                    if tokio::fs::try_exists(session_dir.join("master.m3u8"))
                        .await
                        .unwrap_or(false)
                    {
                        tracing::info!(
                            session_id = %session_id,
                            exit_code = ?exit_code,
                            "HLS transcode completed within the startup wait (tail-anchored session); keeping it"
                        );
                    }
                    break;
                }
                let stderr = handle.stderr_tail_settled(STDERR_SETTLE_TIMEOUT).await;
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
                handle = hls::start_hls_transcode_with_color(
                    file_path,
                    &session_dir,
                    &tiers,
                    &next,
                    audio_mode,
                    effective_start,
                    audio_channels,
                    options.audio_index,
                    burn_in_stream,
                    &color_plan,
                )
                .await?;
                active_encoder = next;
                if active_encoder.name == sw_video_enc {
                    fell_back_to_software = true;
                }
                // Give the fallback stage the same bounded chance to prove itself.
                startup = hls::wait_for_startup(
                    &mut handle,
                    &session_dir.join("master.m3u8"),
                    self.startup_wait,
                )
                .await
                .map_err(|e| HlsServiceError::Hls(hls::HlsError::IoError(e.to_string())))?;
            }

            // A slow first segment is not a failure: the session returns and the client's
            // manifest poll covers the rest.
            if startup == hls::StartupState::Running {
                tracing::debug!(
                    session_id = %session_id,
                    "master.m3u8 not written within the startup wait — the client's manifest retry covers it"
                );
            }

            // Died inside the startup window without real content: the anchor was past the
            // video's last frame.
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
                    // A dead anchor is a position problem, not an encoder problem: retry
                    // from the configured mechanism again so a fallback cascade does not
                    // strand the session on software. Keep the SDR fallback once taken.
                    active_encoder = if hdr_fell_back_to_sdr {
                        let mut sdr_encoder = hls::resolve_session_encoder(
                            self.encoder.clone(),
                            codec,
                            self.av1_gpu_ladder,
                        );
                        if color_plan != ColorPlan::LegacySdr || burn_in_stream.is_some() {
                            sdr_encoder = sdr_encoder.without_gpu_ladder();
                        }
                        sdr_encoder
                    } else {
                        encoder.clone()
                    };
                    fell_back_to_software = active_encoder.name == sw_video_enc;
                    continue;
                }
                // Exhausted: surface a start error rather than a dead session that would stall
                // every player.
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

        // Effective decode mode used by this session, proving the running pipeline matches
        // the boot verdict.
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

        let bg_session_id = session_id.clone();
        let bg_session_dir = session_dir.clone();

        // Touch the dir so cleanup does not delete it before ffmpeg writes segments.
        if let Err(e) = hls::touch_session_dir(&session_dir).await {
            tracing::warn!(
                session_id = %session_id,
                error = %e,
                "failed to touch HLS session dir after spawn"
            );
        }

        // Register so `end_session` can cancel it; the task deregisters on every exit path.
        let (cancel_tx, cancel_rx) = watch::channel(false);
        let transcode_pid = handle.pid();
        {
            let mut entry = SessionEntry {
                item_id: item_id.clone(),
                completed: false,
                producer_live: true,
                share_key: Some(share_key),
                tiers: tiers.clone(),
                delivered_mode: color_plan.delivered_mode().to_owned(),
                readers: lifecycle::ReaderTable::default(),
                user_id: owner.owner_key(),
                library_id: owner.library_id().clone(),
                party_id: options.party_id,
                guest_token: owner.guest_token().map(str::to_string),
                started_at: std::time::Instant::now(),
                segments_served: 0,
                cancel: cancel_tx,
                transcode_pid,
                paused: false,
                pace_paused: false,
                budget_paused: false,
                last_segment_request: std::time::Instant::now(),
                reader_positions: HashMap::new(),
                last_grant_check: HashMap::new(),
            };
            // The starting client is the producer's first reader.
            debug_assert_eq!(
                entry
                    .readers
                    .attach(reader, owner_key.clone(), lifecycle::now()),
                lifecycle::AttachOutcome::Attached,
                "a fresh producer's reader table cannot be full"
            );
            entry.reader_positions.insert(owner_key.clone(), 0.0);
            let mut sessions = lock_unpoisoned(&self.sessions);
            sessions.insert(bg_session_id.clone(), entry);
        }
        let sessions_registry = self.sessions.clone();
        // The spawn closure is `move`, so it gets its own PathBuf.
        let bg_file_path = file_path.to_path_buf();
        let teardown_grace = self.teardown_grace;
        let pause_grace = self.pause_grace;
        let last_reader_grace = self.last_reader_grace;
        let source_check_interval = self.source_check_interval;
        let bg_source = source;
        // Captured for resume: the task re-acquires these exact semaphores.
        let global_sem = self.semaphore.clone();
        let per_user_sem = self.per_user_semaphore(&permit_key);
        // The resume arm consults the party registry so a party session only wakes while
        // the room is playing.
        let party_registry = self.party_registry.clone();
        let segment_readers = self.segment_readers.clone();
        let service_for_budgets = self.clone();
        let lookahead_limit = self.lookahead_limit;
        let budget_enforcement_enabled = self.max_session_bytes > 0 || self.max_cache_bytes > 0;
        let producer_stall_timeout = self.producer_stall_timeout;
        let stall_check_interval =
            StallTracker::<supervisor::OutputSignature>::poll_interval(producer_stall_timeout);
        // The root shutdown token: the task selects on it, stops the producer with a
        // bounded SIGTERM→SIGKILL, and the binary awaits it.
        let shutdown = self.shutdown.clone();
        let shutdown_token = shutdown.as_ref().map(|coordinator| coordinator.token());
        let stop_policy = mariner_media::process::DEFAULT_STOP_POLICY;

        let session_task = async move {
            // The slot lives here, not in `start_session`, so concurrent sessions are capped
            // globally and per user. Suspended sessions drop the permits and re-acquire them
            // before SIGCONT, so a paused tab cannot pin the single global slot.
            let mut user_permit = Some(user_permit);
            let mut permit = Some(permit);
            let mut cancel_rx = Some(cancel_rx);

            let mut idle_check = tokio::time::interval(IDLE_CHECK_INTERVAL);
            idle_check.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            let mut pause_check = tokio::time::interval(PAUSE_CHECK_INTERVAL);
            pause_check.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            // Two timers: readership (reap an abandoned session) and source identity (fail
            // on a changed file).
            let mut reader_check = tokio::time::interval(READER_CHECK_INTERVAL);
            reader_check.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            let mut source_check = tokio::time::interval(source_check_interval);
            source_check.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            let mut stall_check = tokio::time::interval(stall_check_interval);
            stall_check.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            let mut budget_check = tokio::time::interval(if budget_enforcement_enabled {
                BUDGET_CHECK_INTERVAL
            } else {
                Duration::from_secs(3600)
            });
            budget_check.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            // Two-signal stall tracking: both output-file and child CPU progress must
            // stay flat for the full timeout before the producer is reaped.
            let mut stall_tracker =
                StallTracker::<supervisor::OutputSignature>::new(producer_stall_timeout);
            // The task outlives the transcode so a COMPLETED session's dir is reaped after
            // `teardown_grace` instead of waiting for the TTL cleanup; the loop exits only
            // via a watchdog abort.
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
                                    .stderr_tail_settled(STDERR_SETTLE_TIMEOUT)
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
                        // Playback is over: stop counting the session active for the
                        // trickplay gate and clear the pause pid.
                        if let Some(entry) =
                            lock_unpoisoned(&sessions_registry).get_mut(&bg_session_id)
                        {
                            entry.completed = true;
                            entry.producer_live = false;
                            entry.transcode_pid = None;
                        }
                        // Release the slot as soon as the transcode ends instead of pinning it
                        // to the idle reap: party sessions are never DELETEd, and their dir keeps
                        // serving the buffered tail.
                        drop(user_permit.take());
                        drop(permit.take());
                        continue;
                    }
                    _ = idle_check.tick() => {
                        // Party sessions are kept alive by presence, not request activity: a
                        // paused room makes no requests and must not be reaped. This arm is the
                        // backstop for a room that vanished without teardown ending the session.
                        let party_id = {
                            let sessions = lock_unpoisoned(&sessions_registry);
                            sessions.get(&bg_session_id).and_then(|e| e.party_id.clone())
                        };
                        let room_alive = match (&party_registry, &party_id) {
                            (Some(registry), Some(pid)) => registry.room_exists(pid).await,
                            _ => false,
                        };
                        if !room_alive
                            && !teardown_grace.is_zero()
                            && session_dir_idle(&bg_session_dir, teardown_grace).await
                        {
                            break Abort::Idle;
                        }
                        continue;
                    }
                    _ = pause_check.tick() => {
                        if maybe_pause_transcode(&sessions_registry, &bg_session_id, pause_grace)
                            .await
                        {
                            // Just suspended: release the slot so a paused tab cannot pin it.
                            drop(user_permit.take());
                            drop(permit.take());
                            tracing::info!(
                                session_id = %bg_session_id,
                                "HLS transcode slot released while suspended"
                            );
                            continue;
                        }
                        // Resumed: re-acquire the slot BEFORE SIGCONT so a running transcode
                        // always holds a permit. Bounded per tick, so the next tick retries. A
                        // party session also needs the room playing.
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
                            && let Some((up, gp)) = resume_suspended_transcode(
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
                        // Lookahead pacing only runs while the session is otherwise
                        // active and holds its permits. A pace/budget pause keeps them.
                        if permit.is_some() {
                            if maybe_pause_for_lookahead(
                                &sessions_registry,
                                &bg_session_id,
                                &bg_session_dir,
                                lookahead_limit,
                            )
                            .await
                            {
                                tracing::info!(
                                    session_id = %bg_session_id,
                                    lookahead_s = lookahead_limit.map(|d| d.as_secs()),
                                    "HLS transcode pace-paused (encoded lead)"
                                );
                            } else if maybe_resume_for_lookahead(
                                &sessions_registry,
                                &bg_session_id,
                                &bg_session_dir,
                                lookahead_limit,
                            )
                            .await
                            {
                                tracing::info!(
                                    session_id = %bg_session_id,
                                    "HLS transcode resumed after lookahead catch-up"
                                );
                            }
                        }
                        continue;
                    }
                    _ = reader_check.tick() => {
                        // The last reader left and did not come back within the grace. Party
                        // sessions are presence-owned, never refcount-owned. A completed
                        // session uses the teardown grace as its post-last-reader reuse window.
                        if last_reader_should_reap(
                            &sessions_registry,
                            &bg_session_id,
                            last_reader_grace,
                            teardown_grace,
                        )
                        .await
                        {
                            break Abort::LastReader;
                        }
                        continue;
                    }
                    _ = budget_check.tick() => {
                        service_for_budgets.enforce_budgets().await;
                        continue;
                    }
                    _ = stall_check.tick() => {
                        let state = {
                            let sessions = lock_unpoisoned(&sessions_registry);
                            sessions.get(&bg_session_id).map(|entry| {
                                (
                                    entry.completed,
                                    entry.paused || entry.pace_paused || entry.budget_paused,
                                    entry.transcode_pid,
                                )
                            })
                        };
                        let Some((completed, paused, pid)) = state else {
                            stall_tracker.reset();
                            continue;
                        };
                        if completed || paused || pid.is_none() {
                            stall_tracker.reset();
                            continue;
                        }
                        let Some(pid) = pid else {
                            stall_tracker.reset();
                            continue;
                        };
                        let cpu = mariner_media::process::child_cpu_ticks(pid).await;
                        if cpu.is_none() {
                            // No reliable CPU reading on this platform/process: fail safe
                            // and do not auto-teardown on output-only evidence.
                            stall_tracker.reset();
                            continue;
                        }
                        let signature = supervisor::output_signature(&bg_session_dir).await;
                        if stall_tracker.observe(std::time::Instant::now(), signature, cpu) {
                            break Abort::Stalled;
                        }
                        continue;
                    }
                    _ = source_check.tick() => {
                        // A replaced/resized/removed source must fail the session instead of
                        // serving stale bytes.
                        if !bg_source.still_matches(&bg_file_path).await {
                            break Abort::SourceLost;
                        }
                        continue;
                    }
                    changed = async {
                        match cancel_rx.as_mut() {
                            Some(rx) => match rx.changed().await {
                                Ok(()) => Some(*rx.borrow()),
                                Err(_) => {
                                    // The registry entry vanished, so the channel can never
                                    // yield again: disarm it, since an always-Ready branch would
                                    // busy-spin this loop.
                                    cancel_rx = None;
                                    None
                                }
                            },
                            None => std::future::pending().await,
                        }
                    } => changed,
                    // Shutting down: stop the producer with the bounded stop policy below.
                    _ = async {
                        match &shutdown_token {
                            Some(token) => token.cancelled().await,
                            None => std::future::pending::<()>().await,
                        }
                    } => break Abort::Shutdown,
                };
                if let Some(true) = cancelled {
                    break Abort::Cancelled;
                }
            };

            // Every exit path tears down: kill the transcode, drop the page cache, remove
            // the dir, deregister.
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
                Abort::LastReader => {
                    tracing::info!(
                        session_id = %bg_session_id,
                        grace_s = last_reader_grace.as_secs(),
                        "HLS session's last reader left; tearing down"
                    );
                }
                Abort::SourceLost => {
                    tracing::warn!(
                        session_id = %bg_session_id,
                        source = %bg_file_path.display(),
                        "HLS source changed or disappeared; failing the session"
                    );
                }
                Abort::Stalled => {
                    tracing::warn!(
                        session_id = %bg_session_id,
                        timeout_s = producer_stall_timeout.as_secs(),
                        "HLS producer stalled (no output or CPU progress); tearing down"
                    );
                }
                Abort::Shutdown => {
                    tracing::info!(
                        session_id = %bg_session_id,
                        "shutdown: stopping the HLS producer"
                    );
                }
            }
            // Drop the per-session reader semaphore so the map does not grow per session served.
            lock_unpoisoned(&segment_readers).remove(&bg_session_id);
            lock_unpoisoned(&service_for_budgets.inflight_segments).remove(&bg_session_id);
            // Stop the child explicitly (SIGTERM, then bounded SIGKILL) instead of relying on
            // `kill_on_drop`, so a D-state child is visible.
            let stopped = handle.terminate(stop_policy).await;
            if !stopped.is_reaped() {
                tracing::warn!(
                    session_id = %bg_session_id,
                    outcome = ?stopped,
                    "HLS producer could not be reaped during teardown"
                );
            }
            let shutting_down = matches!(abort, Abort::Shutdown);
            if !shutting_down {
                // Evict the segments' pages before unlinking so counted memory drops immediately.
                mariner_media::util::drop_dir_page_cache(&bg_session_dir).await;
                if let Err(e) = tokio::fs::remove_dir_all(&bg_session_dir).await
                    && e.kind() != std::io::ErrorKind::NotFound
                {
                    tracing::warn!(
                        session_id = %bg_session_id,
                        error = %e,
                        "failed to clean up HLS session dir"
                    );
                }
                // The transcode read the whole source; drop its pages so playback does not
                // leave multi-GB of counted cache behind.
                mariner_media::util::drop_file_page_cache(&bg_file_path);
            }
            // Shutdown skips the unlink (it can block on a hung mount); TTL cleanup or the
            // next boot reclaims it.
            lock_unpoisoned(&sessions_registry).remove(&bg_session_id);
        };
        match &shutdown {
            Some(coordinator) => coordinator.spawn("hls-session", session_task),
            None => {
                tokio::spawn(session_task);
            }
        }

        let master_playlist_path = session_dir.join("master.m3u8");

        Ok((
            HlsSessionInfo {
                session_id,
                session_dir,
                master_playlist_path,
                tiers,
                delivered_mode: color_plan.delivered_mode().to_owned(),
            },
            effective_start,
        ))
    }

    /// Orchestrate a full session start: resolve metadata, clamp the start, start the
    /// transcode, record the playback row, publish the event — ending the session on any
    /// later failure so a Busy error never leaves a row and a DB hiccup never holds the
    /// slot. `options.start_seconds` must already be finite.
    pub async fn start_playback_session(
        &self,
        stream: &StreamService,
        playback: &PlaybackService,
        events: &EventBus,
        request: PlaybackRequest,
        options: HlsSessionOptions,
    ) -> Result<StartedHlsSession, HlsServiceError> {
        self.start_session_with_history(stream, Some(playback), events, request, options)
            .await
    }

    /// `None` delegates progress to a revision-aware client. Authorization,
    /// producer ownership, effective start and stream events stay identical.
    pub async fn start_session_with_history(
        &self,
        stream: &StreamService,
        playback: Option<&PlaybackService>,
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

        // Resolve metadata: validates the item and file, and viewability for restricted
        // sessions.
        let meta: StreamMetadata = stream
            .resolve_metadata(
                item_id.clone(),
                restriction.as_ref(),
                Some((&user_id, is_admin)),
            )
            .await?;

        // Stored so serving can re-check the grant per request, so a revoked grant cuts an
        // ongoing session off.
        let library_id = media_item::find_by_id(&stream.pool(), item_id.clone())
            .await
            .map_err(|e| HlsServiceError::Database(e.to_string()))?
            .library_id;

        let file_path = Path::new(&meta.file_path);

        // Clamp to the probed duration when known, and to an absolute bound otherwise.
        let start_seconds =
            resolve_requested_start(file_path, meta.duration_seconds, options.start_seconds).await;

        // Party-owned sessions record every participant's status through the
        // party's authoritative clock; they must not reset only the HLS owner's
        // solo playback row here.
        let party_owned = options.party_id.is_some();

        // Start the transcode first: a Busy failure must not leave a stream event or
        // playback row behind.
        let (info, actual_start_seconds) = self
            .start_session(
                &stream.pool(),
                item_id.clone(),
                file_path,
                restriction.as_ref(),
                HlsSessionOwner::User {
                    user_id: user_id.clone(),
                    library_id,
                },
                HlsSessionOptions {
                    audio_index: options.audio_index,
                    start_seconds,
                    client_id: options.client_id,
                    party_id: options.party_id,
                    per_user_permit_key: options.per_user_permit_key,
                    subtitle_track_id: options.subtitle_track_id,
                    hdr: options.hdr,
                },
            )
            .await?;

        if let Some(playback) = playback.filter(|_| !party_owned) {
            // End the session if the row write fails, so a DB hiccup cannot hold the slot for
            // the idle timeout.
            if let Err(e) = playback
                .start_session(
                    user_id.clone(),
                    item_id.clone(),
                    PlaybackSessionOptions {
                        // Report the EFFECTIVE anchor so the row and response match where the
                        // transcode began.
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

    /// Start a guest session: no grant check, parental restriction, playback row, or
    /// stream event — the token's validated scope is the access control. The session is
    /// bound to `token` so serving can verify the requester.
    pub async fn start_guest_session(
        &self,
        stream: &StreamService,
        item_id: ItemId,
        token: String,
        options: HlsSessionOptions,
    ) -> Result<StartedHlsSession, HlsServiceError> {
        // Resolve metadata without viewer/restriction: the file must exist, no per-user
        // grants apply.
        let meta: StreamMetadata = stream.resolve_metadata(item_id.clone(), None, None).await?;

        let library_id = media_item::find_by_id(&stream.pool(), item_id.clone())
            .await
            .map_err(|e| HlsServiceError::Database(e.to_string()))?
            .library_id;

        let file_path = Path::new(&meta.file_path);
        let start_seconds =
            resolve_requested_start(file_path, meta.duration_seconds, options.start_seconds).await;

        // Guests never create per-user playback state: no row, no stream event.
        let (info, actual_start_seconds) = self
            .start_session(
                &stream.pool(),
                item_id,
                file_path,
                None,
                HlsSessionOwner::Guest { token, library_id },
                HlsSessionOptions {
                    audio_index: None,
                    start_seconds,
                    client_id: options.client_id,
                    party_id: None,
                    per_user_permit_key: options.per_user_permit_key,
                    subtitle_track_id: options.subtitle_track_id,
                    hdr: options.hdr,
                },
            )
            .await?;

        Ok(StartedHlsSession {
            info,
            start_seconds: actual_start_seconds,
            duration_seconds: meta.duration_seconds,
        })
    }

    /// Resolve the session dir, or `None` when `session_id` is not a UUID (the route maps
    /// that to 404). Never join raw URL input into the cache path: a `..` segment would
    /// escape it.
    pub fn session_dir(&self, session_id: &str) -> Option<PathBuf> {
        hls::is_valid_session_id(session_id).then(|| self.cache_dir.join(session_id))
    }

    /// Per-share-key creation lock, so exactly one caller spawns and the rest attach. The
    /// inner tokio mutex is held across the spawn path's awaits; the outer map lock is
    /// synchronous, and idle entries are pruned opportunistically.
    fn creation_lock(&self, key: &SessionShareKey) -> Arc<AsyncMutex<()>> {
        let mut locks = lock_unpoisoned(&self.creation_locks);
        locks.retain(|_, lock| Arc::strong_count(lock) > 1);
        locks
            .entry(key.clone())
            .or_insert_with(|| Arc::new(AsyncMutex::new(())))
            .clone()
    }

    /// Attach a reader to a matching producer or retained completed output and
    /// return its session info; `None` means the caller must spawn.
    async fn try_attach_session(
        &self,
        key: &SessionShareKey,
        reader: &str,
        reader_user: &str,
    ) -> Result<Option<HlsSessionInfo>, HlsServiceError> {
        let mut sessions = lock_unpoisoned(&self.sessions);
        for (session_id, entry) in sessions.iter_mut() {
            if entry.share_key.as_ref() != Some(key) {
                continue;
            }
            // A completed entry is reusable while it remains retained (inside its
            // teardown/last-reader grace); it has no ffmpeg and holds no permits.
            if entry.readers.attach(
                reader.to_string(),
                reader_user.to_string(),
                lifecycle::now(),
            ) == lifecycle::AttachOutcome::Refused
            {
                return Err(HlsServiceError::ReaderLimitReached);
            }
            entry
                .reader_positions
                .entry(reader_user.to_string())
                .or_insert(0.0);
            return Ok(Some(HlsSessionInfo {
                session_id: session_id.clone(),
                session_dir: self.cache_dir.join(session_id),
                master_playlist_path: self.cache_dir.join(session_id).join("master.m3u8"),
                tiers: entry.tiers.clone(),
                delivered_mode: entry.delivered_mode.clone(),
            }));
        }
        Ok(None)
    }

    /// Detach `reader` from every session except the producer this start attaches to. Only
    /// the last reader's departure cancels; party sessions are presence-owned and skipped.
    async fn detach_client_from_previous_sessions(&self, reader: &str, keep: &SessionShareKey) {
        let now = lifecycle::now();
        let mut finished = Vec::new();
        {
            let mut sessions = lock_unpoisoned(&self.sessions);
            for (session_id, entry) in sessions.iter_mut() {
                if entry.party_id.is_some() {
                    continue;
                }
                if entry.share_key.as_ref() == Some(keep) {
                    continue;
                }
                if !entry.readers.detach(reader, now) {
                    continue;
                }
                let stale: Vec<String> = entry
                    .reader_positions
                    .keys()
                    .filter(|key| !entry.readers.has_user(key))
                    .cloned()
                    .collect();
                for key in stale {
                    entry.reader_positions.remove(&key);
                }
                if entry.readers.is_empty() {
                    if entry.producer_live || entry.completed {
                        if self.teardown_grace.is_zero() && entry.completed {
                            let _ = entry.cancel.send(true);
                            finished.push(session_id.clone());
                        }
                    } else {
                        let _ = entry.cancel.send(true);
                        finished.push(session_id.clone());
                    }
                }
            }
            for session_id in &finished {
                sessions.remove(session_id);
            }
        }
        for session_id in &finished {
            self.remove_session_dir(session_id).await;
        }
    }

    /// Readers attached to `session_id` (0 for an unknown session).
    pub async fn session_reader_count(&self, session_id: &str) -> usize {
        let sessions = lock_unpoisoned(&self.sessions);
        sessions
            .get(session_id)
            .map(|entry| entry.readers.len())
            .unwrap_or(0)
    }

    /// Read-only snapshots of every session (live and completed) for admin diagnostics:
    /// one registry pass copies the facts, then reader counts are added. No token, path, or
    /// handle escapes the service.
    pub async fn session_snapshots(&self) -> Vec<HlsSessionSnapshot> {
        /// Registry facts copied under the sessions lock; permit counts are added after.
        struct EntryFacts {
            session_id: String,
            item_id: ItemId,
            library_id: LibraryId,
            scope: HlsSessionScope,
            completed: bool,
            holds_transcode_slot: bool,
            paused: bool,
            transcode_pid: Option<u32>,
            reader_count: usize,
            reader_last_attached_at: Option<std::time::Instant>,
            segments_served: u64,
            source: Option<HlsSourceIdentity>,
            start_seconds: f64,
            tier_names: Vec<String>,
            audio_passthrough: Option<bool>,
            output_codec: Option<&'static str>,
            started_at: std::time::Instant,
            last_segment_request: std::time::Instant,
        }

        let facts: Vec<EntryFacts> = {
            let sessions = lock_unpoisoned(&self.sessions);
            sessions
                .iter()
                .map(|(session_id, entry)| EntryFacts {
                    session_id: session_id.clone(),
                    item_id: entry.item_id.clone(),
                    library_id: entry.library_id.clone(),
                    scope: if let Some(party_id) = &entry.party_id {
                        HlsSessionScope::Party {
                            party_id: party_id.clone(),
                        }
                    } else if entry.guest_token.is_some() {
                        HlsSessionScope::Guest
                    } else {
                        HlsSessionScope::User {
                            user_id: entry.user_id.clone(),
                        }
                    },
                    completed: entry.completed,
                    // A suspended producer released its permits, so a held slot means live,
                    // unpaused, not completed.
                    holds_transcode_slot: entry.producer_live && !entry.paused && !entry.completed,
                    paused: entry.paused,
                    transcode_pid: entry.transcode_pid,
                    reader_count: entry.readers.len(),
                    reader_last_attached_at: entry.readers.last_attached_at(),
                    segments_served: entry.segments_served,
                    source: entry.share_key.as_ref().map(|key| HlsSourceIdentity {
                        modified_unix_secs: key.source.modified_ms / 1_000,
                        size_bytes: key.source.size,
                    }),
                    start_seconds: entry
                        .share_key
                        .as_ref()
                        .map(|key| key.start_ms as f64 / 1_000.0)
                        .unwrap_or(0.0),
                    tier_names: entry.tiers.iter().map(|t| t.name.to_string()).collect(),
                    audio_passthrough: entry
                        .share_key
                        .as_ref()
                        .map(|key| matches!(key.audio, lifecycle::AudioKey::Passthrough)),
                    output_codec: entry.share_key.as_ref().map(|key| match key.output_codec {
                        lifecycle::CodecKey::H264 => "h264",
                        lifecycle::CodecKey::Hevc => "hevc",
                        lifecycle::CodecKey::Av1 => "av1",
                    }),
                    started_at: entry.started_at,
                    last_segment_request: entry.last_segment_request,
                })
                .collect()
        };

        // Read the reader semaphores in one pass, holding each map lock only for its counts.
        let segment_permits: HashMap<String, u32> = {
            let readers = lock_unpoisoned(&self.segment_readers);
            readers
                .iter()
                .map(|(session_id, semaphore)| {
                    let held = MAX_SEGMENT_READERS_PER_SESSION
                        .saturating_sub(semaphore.available_permits());
                    (session_id.clone(), held as u32)
                })
                .collect()
        };

        facts
            .into_iter()
            .map(|fact| {
                let last_activity_at = fact
                    .last_segment_request
                    .max(fact.started_at)
                    .max(fact.reader_last_attached_at.unwrap_or(fact.started_at));
                HlsSessionSnapshot {
                    session_id: fact.session_id.clone(),
                    item_id: fact.item_id,
                    library_id: fact.library_id,
                    scope: fact.scope,
                    completed: fact.completed,
                    holds_transcode_slot: fact.holds_transcode_slot,
                    paused: fact.paused,
                    transcode_pid: fact.transcode_pid,
                    reader_count: fact.reader_count,
                    segment_readers_in_flight: segment_permits
                        .get(&fact.session_id)
                        .copied()
                        .unwrap_or(0),
                    segments_served: fact.segments_served,
                    source: fact.source,
                    start_seconds: fact.start_seconds,
                    tier_names: fact.tier_names,
                    audio_passthrough: fact.audio_passthrough,
                    output_codec: fact.output_codec,
                    started_at: fact.started_at,
                    last_activity_at,
                }
            })
            .collect()
    }

    /// Test-only seam for the diagnostics view; never in a production build.
    #[cfg(any(test, feature = "test-utils"))]
    pub async fn register_test_session_for_diagnostics(&self, seed: HlsTestSessionSeed) {
        let (cancel, _rx) = watch::channel(false);
        let owner_key = match &seed.scope {
            HlsSessionScope::User { user_id } => user_id.clone(),
            HlsSessionScope::Party { party_id } => party_permit_key(party_id),
            HlsSessionScope::Guest => "guest:test".to_string(),
        };
        let mut readers = lifecycle::ReaderTable::default();
        for reader in 0..seed.reader_count {
            readers.attach(
                format!("{owner_key}:reader-{reader}"),
                owner_key.clone(),
                lifecycle::now(),
            );
        }
        let guest_token = matches!(seed.scope, HlsSessionScope::Guest)
            .then(|| "00000000-0000-4000-8000-000000000000".to_string());
        let party_id = match &seed.scope {
            HlsSessionScope::Party { party_id } => Some(party_id.clone()),
            _ => None,
        };
        let user_id = match &seed.scope {
            HlsSessionScope::User { user_id } => user_id.clone(),
            _ => owner_key,
        };
        let entry = SessionEntry {
            item_id: seed.item_id.clone(),
            completed: seed.completed,
            producer_live: seed.producer_live,
            share_key: seed.source.map(|source| {
                SessionShareKey::new(
                    match &seed.scope {
                        HlsSessionScope::User { .. } => ShareScope::Solo,
                        HlsSessionScope::Party { party_id } => ShareScope::Party(party_id.clone()),
                        HlsSessionScope::Guest => ShareScope::Guest("test".to_string()),
                    },
                    seed.item_id.clone(),
                    SourceIdentity {
                        modified_ms: source.modified_unix_secs.saturating_mul(1_000),
                        size: source.size_bytes,
                    },
                    seed.start_seconds,
                    &[],
                    mariner_media::hls::HlsAudioMode::Reencode("aac"),
                    mariner_media::hardware::OutputCodec::H264,
                    &ColorPlan::LegacySdr,
                    None,
                )
            }),
            tiers: Vec::new(),
            delivered_mode: "sdr".to_owned(),
            readers,
            user_id,
            library_id: seed.library_id,
            party_id,
            guest_token,
            started_at: std::time::Instant::now(),
            segments_served: seed.segments_served,
            cancel,
            transcode_pid: seed.transcode_pid,
            paused: seed.paused,
            pace_paused: false,
            budget_paused: false,
            last_segment_request: std::time::Instant::now(),
            reader_positions: HashMap::new(),
            last_grant_check: HashMap::new(),
        };
        lock_unpoisoned(&self.sessions).insert(seed.session_id, entry);
    }

    /// Take a segment-reader permit, or `None` when the session is at
    /// `MAX_SEGMENT_READERS_PER_SESSION` and the route should answer 429. The
    /// returned guard also marks `file_path` in-flight so eviction skips it.
    pub async fn try_acquire_segment_reader(
        &self,
        session_id: &str,
        file_path: &str,
    ) -> Option<SegmentReaderPermit> {
        let semaphore = {
            let mut readers = lock_unpoisoned(&self.segment_readers);
            readers
                .entry(session_id.to_string())
                .or_insert_with(|| Arc::new(Semaphore::new(MAX_SEGMENT_READERS_PER_SESSION)))
                .clone()
        };
        let permit = semaphore.try_acquire_owned().ok()?;
        {
            let mut inflight = lock_unpoisoned(&self.inflight_segments);
            *inflight
                .entry(session_id.to_string())
                .or_default()
                .entry(file_path.trim_start_matches('/').to_string())
                .or_insert(0) += 1;
        }
        Some(SegmentReaderPermit {
            session_id: session_id.to_string(),
            file_path: file_path.trim_start_matches('/').to_string(),
            inflight: self.inflight_segments.clone(),
            _permit: permit,
        })
    }

    /// Whether `user_id` may end the session externally: an admin always may, and a party
    /// session belongs to the room's current members (a member who left keeps no kill
    /// switch). Solo sessions keep the owner/reader rule inside `end_session`.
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
            let sessions = lock_unpoisoned(&self.sessions);
            sessions.get(session_id).and_then(|e| e.party_id.clone())
        };
        let Some(party_id) = party_id else {
            return true; // solo — end_session's owner/reader check applies
        };
        let Some(registry) = &self.party_registry else {
            return false; // party-owned session without a registry: deny
        };
        registry.contains_participant(&party_id, user_id).await
    }

    /// End a live session: stop the transcode, remove the dir, release the slot. Only the
    /// owner or an admin may; unknown and foreign sessions both report `SessionNotFound` so
    /// the endpoint never confirms existence. Shared sessions are refcounted — the producer
    /// dies only with its last reader.
    pub async fn end_session(
        &self,
        session_id: &str,
        user_id: &UserId,
        is_admin: bool,
    ) -> Result<(), HlsServiceError> {
        self.end_session_with_client(session_id, user_id, is_admin, None)
            .await
    }

    /// `end_session` with the caller's tab identity, so closing one tab never cancels a
    /// producer another tab still reads.
    pub async fn end_session_with_client(
        &self,
        session_id: &str,
        user_id: &UserId,
        is_admin: bool,
        client_id: Option<&str>,
    ) -> Result<(), HlsServiceError> {
        self.detach_reader(
            session_id,
            user_id.as_str(),
            Some(user_id),
            is_admin,
            client_id,
        )
        .await
    }

    /// End a guest session; only its token may. Unknown and foreign both report
    /// `SessionNotFound`. The token is validated at the API layer first.
    pub async fn end_guest_session(
        &self,
        session_id: &str,
        token: &str,
    ) -> Result<(), HlsServiceError> {
        self.end_guest_session_with_client(session_id, token, None)
            .await
    }

    /// `end_guest_session` with the guest tab's client identity.
    pub async fn end_guest_session_with_client(
        &self,
        session_id: &str,
        token: &str,
        client_id: Option<&str>,
    ) -> Result<(), HlsServiceError> {
        self.detach_reader(session_id, &guest_permit_key(token), None, false, client_id)
            .await
    }

    /// Detach a caller's readers, authorizing owner, admin, attached reader, or current
    /// party participant. The producer is cancelled with its last reader (after the grace
    /// for a live solo/guest producer).
    async fn detach_reader(
        &self,
        session_id: &str,
        user_key: &str,
        user_id: Option<&UserId>,
        is_admin: bool,
        client_id: Option<&str>,
    ) -> Result<(), HlsServiceError> {
        // Decide access first: the party lookup is async, so it must run outside the
        // sessions lock.
        let membership = {
            let sessions = lock_unpoisoned(&self.sessions);
            let Some(entry) = sessions.get(session_id) else {
                return Err(HlsServiceError::SessionNotFound(session_id.to_string()));
            };
            let attached = is_admin || entry.user_id == user_key || entry.has_reader(user_key);
            if attached {
                None
            } else {
                match (&entry.party_id, user_id) {
                    // A party participant may end the room's session; membership is checked
                    // below.
                    (Some(party_id), Some(_)) => Some(party_id.clone()),
                    _ => return Err(HlsServiceError::SessionNotFound(session_id.to_string())),
                }
            }
        };
        if let Some(party_id) = membership {
            let member = match (&self.party_registry, user_id) {
                (Some(registry), Some(user_id)) => {
                    registry.contains_participant(&party_id, user_id).await
                }
                _ => false,
            };
            if !member {
                return Err(HlsServiceError::SessionNotFound(session_id.to_string()));
            }
        }

        // Mutate under one lock so lookup + detach + remove cannot race a vanish.
        let now = lifecycle::now();
        let mut remove_now = false;
        {
            let mut sessions = lock_unpoisoned(&self.sessions);
            let Some(entry) = sessions.get_mut(session_id) else {
                return Err(HlsServiceError::SessionNotFound(session_id.to_string()));
            };
            let is_party = entry.party_id.is_some();
            match client_id {
                Some(client_id) => {
                    entry
                        .readers
                        .detach(&reader_key(user_key, Some(client_id)), now);
                    if !entry.readers.has_user(user_key) {
                        entry.reader_positions.remove(user_key);
                    }
                }
                None => {
                    entry.readers.detach_user(user_key, now);
                    entry.reader_positions.remove(user_key);
                }
            }
            // A party end is the room's kill switch: presence-owned, so end it now whatever
            // the readers. An admin ending someone else's session is the operator kill
            // switch; an admin ending their own is just a viewer detaching.
            let operator_kill = is_admin && entry.user_id != user_key;
            if operator_kill || is_party {
                remove_now = true;
            } else if entry.readers.is_empty() {
                if entry.producer_live || entry.completed {
                    // Start the grace clock (a legacy caller may never have attached); a
                    // re-attach clears it and the task's reader arm tears down. A completed
                    // entry uses the teardown grace as its reuse window; 0 means immediate.
                    if entry.completed && self.teardown_grace.is_zero() {
                        remove_now = true;
                    } else {
                        entry.readers.mark_empty(now);
                    }
                } else {
                    remove_now = true;
                }
            }
            if remove_now {
                let _ = entry.cancel.send(true);
                sessions.remove(session_id);
            }
        }
        if remove_now {
            self.remove_session_dir(session_id).await;
        }
        Ok(())
    }

    /// Remove a session dir and evict its pages; safe when the task's own teardown won the
    /// race.
    async fn remove_session_dir(&self, session_id: &str) {
        if let Some(dir) = self.session_dir(session_id) {
            mariner_media::util::drop_dir_page_cache(&dir).await;
            if let Err(e) = tokio::fs::remove_dir_all(&dir).await
                && e.kind() != std::io::ErrorKind::NotFound
            {
                tracing::warn!(
                    session_id = %session_id,
                    error = %e,
                    "failed to remove HLS session dir on end"
                );
            }
        }
        lock_unpoisoned(&self.segment_readers).remove(session_id);
        lock_unpoisoned(&self.inflight_segments).remove(session_id);
    }

    /// Whether the session is guest-owned by exactly this token (the token's own validity
    /// is checked at the API layer). Also gates the dir touch, so a foreign request cannot
    /// keep the idle watchdog from firing.
    pub async fn guest_session_owner(&self, session_id: &str, token: &str) -> bool {
        let sessions = lock_unpoisoned(&self.sessions);
        sessions
            .get(session_id)
            .is_some_and(|entry| entry.guest_token.as_deref() == Some(token))
    }

    /// Whether `user_id` may serve files: owner, admin, or a current party participant, AND
    /// the library grant still holds for this user. A leaked session UUID is not a bearer
    /// credential, and the grant re-check cuts a revoked viewer off mid-session.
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
        // Snapshot under the lock; membership and the DB re-check must not hold it across
        // awaits, and ownership is decided BEFORE the freshness window.
        let (party_id, library_id) = {
            let mut sessions = lock_unpoisoned(&self.sessions);
            let Some(entry) = sessions.get_mut(session_id) else {
                return false;
            };
            // Solo/guest sessions serve their owner plus readers explicitly attached to this
            // producer; starting playback is what validated the item for that reader. A
            // leaked UUID grants nothing.
            if entry.party_id.is_none()
                && entry.user_id != user_id.as_str()
                && !entry.has_reader(user_id.as_str())
            {
                return false;
            }
            (entry.party_id.clone(), entry.library_id.clone())
        };
        // Party sessions require a current participant; the lookup is in-memory, and
        // membership stays resolvable until teardown ends the session.
        if let Some(party_id) = party_id {
            let Some(registry) = &self.party_registry else {
                // Party-owned session without a registry (broken wiring): deny.
                return false;
            };
            if !registry.contains_participant(&party_id, user_id).await {
                return false;
            }
        }
        // A revoked grant must cut an ongoing session off, but the indexed re-check — the
        // only DB touch on the serving path — is throttled per requesting user. One party
        // member's check must not stand in for another's, so a revoked member is cut off
        // within their own window.
        {
            let sessions = lock_unpoisoned(&self.sessions);
            if let Some(entry) = sessions.get(session_id)
                && entry
                    .last_grant_check
                    .get(user_id.as_str())
                    .is_some_and(|t| t.elapsed() < GRANT_RECHECK_INTERVAL)
            {
                return true;
            }
        }
        let allowed = access::can_access_library(pool, false, user_id, &library_id)
            .await
            .unwrap_or(false);
        // Cache freshness only on an allowed verdict: a denied check stays stale, so every
        // subsequent request re-checks and the session stays cut off.
        if allowed && let Some(entry) = lock_unpoisoned(&self.sessions).get_mut(session_id) {
            entry
                .last_grant_check
                .insert(user_id.to_string(), std::time::Instant::now());
        }
        allowed
    }

    /// `Some(true)` = finished, `Some(false)` = running, `None` = no such session.
    pub async fn session_completed(&self, session_id: &str) -> Option<bool> {
        let sessions = lock_unpoisoned(&self.sessions);
        sessions.get(session_id).map(|e| e.completed)
    }

    /// Record a `.ts` request for the pause watchdog and the reader-progress map.
    /// Playlist polls must not call this (a paused hls.js client keeps polling).
    pub async fn note_segment_request(
        &self,
        session_id: &str,
        requester_key: &str,
        session_dir: &Path,
        file_path: &str,
    ) {
        let media_end = supervisor::segment_end_seconds(session_dir, file_path).await;
        let mut sessions = lock_unpoisoned(&self.sessions);
        let Some(entry) = sessions.get_mut(session_id) else {
            return;
        };
        entry.last_segment_request = std::time::Instant::now();
        // A plain in-memory counter on the lock this call already holds.
        entry.segments_served = entry.segments_served.saturating_add(1);
        if let Some(media_end) = media_end {
            let current = entry
                .reader_positions
                .get(requester_key)
                .copied()
                .unwrap_or(0.0);
            entry
                .reader_positions
                .insert(requester_key.to_string(), current.max(media_end));
        }
    }

    /// Drop all ephemeral session entries, creation locks, and reader permits — the startup
    /// "no stale entry survives" step. A restart cannot inherit a live session, so anything
    /// still here was registered by test/embedded code.
    pub async fn reset_ephemeral_registry(&self) -> usize {
        let dropped = {
            let mut sessions = lock_unpoisoned(&self.sessions);
            let dropped = sessions.len();
            sessions.clear();
            dropped
        };
        lock_unpoisoned(&self.creation_locks).clear();
        lock_unpoisoned(&self.segment_readers).clear();
        lock_unpoisoned(&self.inflight_segments).clear();
        dropped
    }

    /// Run one per-session/global disk-budget pass. Called by the session task's
    /// budget tick and before admitting a new producer. Serialised so concurrent
    /// sessions cannot evict the same bytes twice.
    pub async fn enforce_budgets(&self) {
        if self.max_session_bytes == 0 && self.max_cache_bytes == 0 {
            return;
        }
        let _budget_guard = self.budget_lock.lock().await;

        #[derive(Clone)]
        struct BudgetFact {
            id: String,
            dir: PathBuf,
            completed: bool,
            readers_empty: bool,
            furthest_behind: f64,
            last_activity: std::time::Instant,
        }

        let snapshot = |service: &HlsService| -> Vec<BudgetFact> {
            let sessions = lock_unpoisoned(&service.sessions);
            sessions
                .iter()
                .map(|(id, entry)| BudgetFact {
                    id: id.clone(),
                    dir: service.cache_dir.join(id),
                    completed: entry.completed,
                    readers_empty: entry.readers.is_empty(),
                    furthest_behind: furthest_behind_seconds(entry),
                    last_activity: entry
                        .last_segment_request
                        .max(entry.started_at)
                        .max(entry.readers.last_attached_at().unwrap_or(entry.started_at)),
                })
                .collect()
        };

        if self.max_session_bytes > 0 {
            for fact in snapshot(self).into_iter().filter(|f| !f.readers_empty) {
                let bytes = supervisor::dir_bytes(&fact.dir).await;
                if bytes <= self.max_session_bytes {
                    self.apply_budget_pause(&fact.id, false);
                    continue;
                }
                let protected = self.inflight_paths(&fact.id);
                let cutoff = fact.furthest_behind - self.seek_back_grace.as_secs_f64();
                let _ = supervisor::evict_consumed_segments(
                    &fact.dir,
                    cutoff,
                    &protected,
                    bytes,
                    self.max_session_bytes,
                )
                .await;
                let after = supervisor::dir_bytes(&fact.dir).await;
                self.apply_budget_pause(&fact.id, after > self.max_session_bytes);
            }
        }

        if self.max_cache_bytes > 0 {
            let mut total = supervisor::cache_root_bytes(&self.cache_dir).await;
            if total > self.max_cache_bytes {
                let mut idle: Vec<BudgetFact> = snapshot(self)
                    .into_iter()
                    .filter(|f| f.completed && f.readers_empty)
                    .collect();
                idle.sort_by_key(|f| f.last_activity);
                for fact in idle {
                    if total <= self.max_cache_bytes {
                        break;
                    }
                    let dir_size = supervisor::dir_bytes(&fact.dir).await;
                    let removed = {
                        let mut sessions = lock_unpoisoned(&self.sessions);
                        if let Some(entry) = sessions.get(&fact.id)
                            && entry.completed
                            && entry.readers.is_empty()
                        {
                            let _ = entry.cancel.send(true);
                            sessions.remove(&fact.id);
                            true
                        } else {
                            false
                        }
                    };
                    if removed {
                        self.remove_session_dir(&fact.id).await;
                        total = total.saturating_sub(dir_size);
                    }
                }
            }
            if total > self.max_cache_bytes {
                let mut active: Vec<BudgetFact> = snapshot(self)
                    .into_iter()
                    .filter(|f| !f.readers_empty)
                    .collect();
                active.sort_by_key(|f| f.last_activity);
                for fact in active {
                    if total <= self.max_cache_bytes {
                        break;
                    }
                    let bytes = supervisor::dir_bytes(&fact.dir).await;
                    let deficit = total.saturating_sub(self.max_cache_bytes);
                    let target = bytes.saturating_sub(deficit);
                    let protected = self.inflight_paths(&fact.id);
                    let cutoff = fact.furthest_behind - self.seek_back_grace.as_secs_f64();
                    let removed = supervisor::evict_consumed_segments(
                        &fact.dir, cutoff, &protected, bytes, target,
                    )
                    .await;
                    total = total.saturating_sub(removed);
                }
            }
        }
    }

    fn inflight_paths(&self, session_id: &str) -> HashSet<PathBuf> {
        let inflight = lock_unpoisoned(&self.inflight_segments);
        inflight
            .get(session_id)
            .map(|files| {
                files
                    .keys()
                    .map(|file| self.cache_dir.join(session_id).join(file))
                    .collect()
            })
            .unwrap_or_default()
    }

    fn apply_budget_pause(&self, session_id: &str, should_pause: bool) {
        let mut sessions = lock_unpoisoned(&self.sessions);
        let Some(entry) = sessions.get_mut(session_id) else {
            return;
        };
        if entry.completed || entry.transcode_pid.is_none() {
            entry.budget_paused = false;
            return;
        }
        if should_pause {
            if entry.paused || entry.pace_paused || entry.budget_paused {
                return;
            }
            let Some(pid) = entry.transcode_pid else {
                return;
            };
            // SAFETY: `pid` is the session's owned ffmpeg child; SIGSTOP is
            // async-signal-safe and never blocks.
            if unsafe { libc::kill(pid as i32, libc::SIGSTOP) } == 0 {
                entry.budget_paused = true;
                tracing::info!(
                    session_id = %session_id,
                    "HLS transcode paused by per-session disk budget"
                );
            }
        } else if entry.budget_paused {
            if entry.paused || entry.pace_paused {
                entry.budget_paused = false;
                return;
            }
            let Some(pid) = entry.transcode_pid else {
                entry.budget_paused = false;
                return;
            };
            // SAFETY: same owned child as the SIGSTOP path; SIGCONT is
            // async-signal-safe and never blocks.
            if unsafe { libc::kill(pid as i32, libc::SIGCONT) } == 0 {
                entry.budget_paused = false;
                tracing::info!(
                    session_id = %session_id,
                    "HLS transcode resumed after disk-budget eviction"
                );
            }
        }
    }

    /// Clean up expired session dirs and purge registry entries whose dir is gone. Called
    /// by the background cleanup task.
    pub async fn cleanup_expired(&self) -> Result<u64, HlsServiceError> {
        let removed: u64 = hls::cleanup_expired(&self.cache_dir, self.segment_ttl)
            .await
            .map_err(HlsServiceError::Hls)?;

        // Completed sessions keep their entry while the dir is still servable, so purge
        // entries whose dir is already gone in this pass. Snapshot ids and probe without the
        // lock; a session id is never re-minted, so a probed-dead id cannot gain a new session
        // before the purge.
        let ids: Vec<String> = {
            let sessions = lock_unpoisoned(&self.sessions);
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
            let mut sessions = lock_unpoisoned(&self.sessions);
            let mut purged = 0_u64;
            for id in &dead {
                if sessions.remove(id.as_str()).is_some() {
                    purged += 1;
                }
            }
            purged
        };
        // Drop the dead sessions' reader semaphores; the map stays bounded by live sessions.
        if !dead.is_empty() {
            let mut readers = lock_unpoisoned(&self.segment_readers);
            for id in &dead {
                readers.remove(id.as_str());
            }
            let mut inflight = lock_unpoisoned(&self.inflight_segments);
            for id in &dead {
                inflight.remove(id.as_str());
            }
        }

        // The per-user map is deliberately NOT pruned here. Pruning on "all permits
        // available" races an in-flight acquire: the pending permit lands on an orphaned
        // semaphore and the cap is exceeded by one. Party entries are pruned by
        // `PartyService` instead, under the room's session-op lock.

        Ok(removed + purged)
    }
}

/// The party's own permit key, so a shared session never consumes the starter's cap.
pub(crate) fn party_permit_key(party_id: &PartyId) -> String {
    format!("party:{party_id}")
}

/// The share link's own permit key, so a guest stream never consumes a user's cap.
fn guest_permit_key(token: &str) -> String {
    format!("guest:{token}")
}

/// Requester key for a guest segment request (matches the session's reader key).
pub fn guest_reader_key(token: &str) -> String {
    guest_permit_key(token)
}

/// An mtime older than `idle` means no client touched the session. A missing dir counts
/// as idle so the orphaned transcode is reaped.
async fn session_dir_idle(session_dir: &Path, idle: Duration) -> bool {
    match tokio::fs::metadata(session_dir).await {
        Ok(meta) => match meta.modified() {
            Ok(modified) => modified.elapsed().map(|age| age > idle).unwrap_or(false),
            Err(_) => false,
        },
        Err(_) => true,
    }
}

/// Whether a suspended party transcode may resume: only while the room is playing. A
/// member joining a paused room fetches existing segments to render a frame, and waking
/// the encoder for that is waste. Solo sessions keep request-driven resume.
fn party_resume_allowed(room_playing: Option<bool>) -> bool {
    room_playing.unwrap_or(true)
}

/// The room's timeline state: `Some(playing)` for a party session whose room exists,
/// `None` for solo sessions or removed rooms.
async fn party_room_playing(
    party_registry: &Option<PartyRegistry>,
    sessions: &Arc<Mutex<HashMap<String, SessionEntry>>>,
    session_id: &str,
) -> Option<bool> {
    let Some(registry) = party_registry else {
        return None;
    };
    let party_id = {
        let sessions = lock_unpoisoned(sessions);
        sessions.get(session_id).and_then(|e| e.party_id.clone())
    };
    let party_id = party_id?;
    registry.transport_playing(&party_id).await
}

/// Whether the last reader's grace has elapsed. When this returns true the entry is
/// removed under the same lock, so a client attaching at that instant is not handed a
/// producer already on its teardown path.
async fn last_reader_should_reap(
    sessions: &Arc<Mutex<HashMap<String, SessionEntry>>>,
    session_id: &str,
    grace: Duration,
    completed_grace: Duration,
) -> bool {
    let mut sessions = lock_unpoisoned(sessions);
    let lapsed = sessions.get(session_id).is_some_and(|entry| {
        let grace = if entry.completed {
            completed_grace
        } else {
            grace
        };
        entry.party_id.is_none() && entry.readers.last_reader_lapsed(lifecycle::now(), grace)
    });
    if lapsed {
        sessions.remove(session_id);
    }
    lapsed
}

/// Whether a suspended session's client is requesting segments again.
async fn session_wants_resume(
    sessions: &Arc<Mutex<HashMap<String, SessionEntry>>>,
    session_id: &str,
    pause_grace: Duration,
) -> bool {
    let sessions = lock_unpoisoned(sessions);
    sessions
        .get(session_id)
        .is_some_and(|e| e.paused && e.last_segment_request.elapsed() < pause_grace)
}

/// Resume a suspended transcode: re-acquire the released slot (per-user then global, the
/// same order as `start_session`), then SIGCONT. Returns the permits for the task to store;
/// `None` when the slot is busy, the session vanished, or SIGCONT failed.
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
    let mut sessions = lock_unpoisoned(sessions);
    let entry = sessions.get_mut(session_id)?;
    let pid = entry.transcode_pid?;
    // SAFETY: `pid` is the transcode we spawned and just re-acquired the slot
    // for; SIGCONT is async-signal-safe and never blocks. ESRCH means the
    // process was killed externally — the completion path clears the pid
    // under this lock. Justification: WI-2 pause watchdog.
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

/// Suspend the transcode (SIGSTOP) when no `.ts` was requested for `pause_grace`; playlist
/// polls never update the clock, so a paused hls.js client still gets suspended. Returns
/// true when it was just suspended and the caller releases the slot. Safe mid-write:
/// playlists only grow and referenced segments are immutable.
async fn maybe_pause_transcode(
    sessions: &Arc<Mutex<HashMap<String, SessionEntry>>>,
    session_id: &str,
    pause_grace: Duration,
) -> bool {
    let mut sessions = lock_unpoisoned(sessions);
    let Some(entry) = sessions.get_mut(session_id) else {
        return false;
    };
    let Some(pid) = entry.transcode_pid else {
        return false;
    };
    if entry.paused || entry.completed || entry.last_segment_request.elapsed() < pause_grace {
        return false;
    }
    // SAFETY: `pid` is the transcode we spawned (registered at session
    // start); SIGSTOP is async-signal-safe and never blocks. ESRCH means the
    // process already exited — the completion path clears the pid, so this
    // is a race, not a real suspend target (the rc check skips it). The
    // pid-reuse window is closed: the zombie holds the pid until `wait`
    // reaps it and the completion path clears `transcode_pid` immediately
    // after, under the same lock (L13). Justification: WI-2 pause
    // watchdog.
    let rc = unsafe { libc::kill(pid as i32, libc::SIGSTOP) };
    if rc == 0 {
        entry.paused = true;
        entry.pace_paused = false;
        entry.budget_paused = false;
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

/// Furthest-behind active reader's media position (seconds relative to the
/// session anchor). A session with no recorded positions is protected from 0.
fn furthest_behind_seconds(entry: &SessionEntry) -> f64 {
    let min = entry
        .reader_positions
        .values()
        .copied()
        .fold(f64::INFINITY, f64::min);
    if min.is_finite() { min } else { 0.0 }
}

async fn maybe_pause_for_lookahead(
    sessions: &Arc<Mutex<HashMap<String, SessionEntry>>>,
    session_id: &str,
    session_dir: &Path,
    limit: Option<Duration>,
) -> bool {
    let Some(limit) = limit else {
        return false;
    };
    let (pid, behind) = {
        let sessions = lock_unpoisoned(sessions);
        let Some(entry) = sessions.get(session_id) else {
            return false;
        };
        if entry.completed
            || entry.paused
            || entry.pace_paused
            || entry.budget_paused
            || entry.transcode_pid.is_none()
        {
            return false;
        }
        (entry.transcode_pid, furthest_behind_seconds(entry))
    };
    let Some(pid) = pid else {
        return false;
    };
    let Some(newest) = supervisor::newest_encoded_seconds(session_dir).await else {
        return false;
    };
    if newest - behind <= limit.as_secs_f64() {
        return false;
    }
    let mut sessions = lock_unpoisoned(sessions);
    let Some(entry) = sessions.get_mut(session_id) else {
        return false;
    };
    if entry.completed || entry.paused || entry.pace_paused || entry.budget_paused {
        return false;
    }
    // SAFETY: `pid` is the transcode registered for this session at spawn; SIGSTOP
    // is async-signal-safe and never blocks. The pid-reuse window is closed by the
    // completion path clearing `transcode_pid` under the same lock after reaping.
    let rc = unsafe { libc::kill(pid as i32, libc::SIGSTOP) };
    if rc == 0 {
        entry.pace_paused = true;
        true
    } else {
        false
    }
}

async fn maybe_resume_for_lookahead(
    sessions: &Arc<Mutex<HashMap<String, SessionEntry>>>,
    session_id: &str,
    session_dir: &Path,
    limit: Option<Duration>,
) -> bool {
    let Some(limit) = limit else {
        return false;
    };
    let (pid, behind, pace_paused) = {
        let sessions = lock_unpoisoned(sessions);
        let Some(entry) = sessions.get(session_id) else {
            return false;
        };
        (
            entry.transcode_pid,
            furthest_behind_seconds(entry),
            entry.pace_paused,
        )
    };
    if !pace_paused {
        return false;
    }
    let Some(pid) = pid else {
        return false;
    };
    let Some(newest) = supervisor::newest_encoded_seconds(session_dir).await else {
        return false;
    };
    if newest - behind > limit.as_secs_f64() {
        return false;
    }
    let mut sessions = lock_unpoisoned(sessions);
    let Some(entry) = sessions.get_mut(session_id) else {
        return false;
    };
    if !entry.pace_paused || entry.paused || entry.budget_paused {
        return false;
    }
    // SAFETY: same owned transcode pid as the SIGSTOP path; SIGCONT is
    // async-signal-safe and never blocks.
    let rc = unsafe { libc::kill(pid as i32, libc::SIGCONT) };
    if rc == 0 {
        entry.pace_paused = false;
        true
    } else {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn audio_probe_distinguishes_unknown_from_probed_no_audio() {
        assert_eq!(audio_probe_for(None), hls::HlsAudioProbe::Unknown);

        let info = crate::MediaTechnicalInfo {
            id: crate::MediaTechnicalInfoId::new(),
            media_item_id: crate::ItemId::new(),
            container: Some("matroska,webm".into()),
            video_codec: Some("h264".into()),
            video_profile: None,
            video_pix_fmt: None,
            color_transfer: None,
            color_primaries: None,
            color_space: None,
            color_range: None,
            mastering_display: None,
            max_content_light_level: None,
            max_frame_average_light_level: None,
            dolby_vision_profile: None,
            dolby_vision_level: None,
            audio_codec: None,
            audio_channels: None,
            audio_sample_rate: None,
            resolution_width: Some(1920),
            resolution_height: Some(1080),
            video_frame_rate: None,
            duration_seconds: Some(60.0),
            created_at: 0,
            updated_at: 0,
        };
        assert_eq!(
            audio_probe_for(Some(&info)),
            hls::HlsAudioProbe::NoAudio,
            "a stored probe with no audio codec means the source has no audio stream"
        );

        let mut with_audio = info;
        with_audio.audio_codec = Some("ac3".into());
        assert_eq!(
            audio_probe_for(Some(&with_audio)),
            hls::HlsAudioProbe::Codec("ac3")
        );
    }

    #[test]
    fn clamp_session_start_bounds_near_end_anchors_by_the_real_video_end() {
        // The container duration can overstate the video end; an anchor in the gap exits
        // with zero segments.
        let container = 3_177.63;
        let video_end = 3_161.93;

        // An anchor in the gap clamps to video end − 1s so the tail has runway.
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
        // No video end: fall back to the container clamp, never a negative anchor.
        let container = 3_177.63;
        assert!((clamp_session_start(3_200.0, container, None) - container).abs() < 0.001);
        assert!((clamp_session_start(500.0, container, None) - 500.0).abs() < 0.001);
        // A degenerate video end (shorter than the runway) floors at 0.
        assert_eq!(clamp_session_start(3_176.0, container, Some(0.4)), 0.0);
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
        // A fresh container has no `./data/hls`; create it before canonicalizing, or the
        // traversal guard gets a relative base.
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

        // A second request stays blocked while she holds her slot (one user cannot hold
        // every slot).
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

        // Dropping the permit frees the slot, so the queued acquire completes.
        drop(alice_permit);
        let retry = tokio::time::timeout(std::time::Duration::from_secs(2), alice_second)
            .await
            .expect("acquire completes once the slot frees")
            .expect("no error");
        drop((bob_permit, retry));
    }

    #[tokio::test]
    async fn per_user_semaphores_survive_cleanup() {
        // The per-user map is not pruned: pruning on "all permits available" races an
        // in-flight acquire.
        let (_tmp, cache) = test_cache_dir();
        let service = HlsService::new(cache, 3600, 4, 2);
        let alice = "550e8400-e29b-41d4-a716-446655440000";
        {
            let _permit = service.acquire_per_user(alice).await.expect("alice");
            assert_eq!(
                lock_unpoisoned(&service.per_user).len(),
                1,
                "entry while in use"
            );
        }
        // Permit dropped — cleanup still keeps the entry (see above).
        service.cleanup_expired().await.expect("cleanup");
        assert_eq!(
            lock_unpoisoned(&service.per_user).len(),
            1,
            "per-user semaphores must survive cleanup"
        );
    }

    #[test]
    fn lock_unpoisoned_recovers_a_poisoned_registry_lock() {
        // A panic under the guard poisons the mutex, but the maps hold plain data, so
        // recover instead of propagating.
        let map = Mutex::new(7_u32);
        let poisoned = std::thread::scope(|scope| {
            scope
                .spawn(|| {
                    let _guard = map.lock().expect("first lock");
                    panic!("poison the registry lock");
                })
                .join()
        });
        assert!(poisoned.is_err(), "the helper thread must have panicked");
        assert_eq!(
            *lock_unpoisoned(&map),
            7,
            "poison recovery must expose the untouched data"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn contended_registry_insert_lookup_and_cleanup_do_not_deadlock() {
        // Exercises the std registry locks under contention: a guard held across an await
        // or an inverted lock order would hang, so the timeout turns that into a failure.
        let (_tmp, cache) = test_cache_dir();
        let service = HlsService::new(cache, 3600, 8, 8);
        let library = test_library_id();

        let mut writers = Vec::new();
        for writer in 0..4 {
            let service = service.clone();
            let library = library.clone();
            writers.push(tokio::spawn(async move {
                for round in 0..50 {
                    let id = format!("contended-{writer}-{round}");
                    // Give the entry a live dir so the concurrent cleanup keeps it.
                    std::fs::create_dir_all(service.cache_dir().join(&id)).expect("session dir");
                    let _rx = register_test_session(&service, &id, "owner", &library, None).await;
                    assert_eq!(
                        service.session_reader_count(&id).await,
                        1,
                        "the inserted session keeps its reader"
                    );
                    assert_eq!(service.session_completed(&id).await, Some(false));
                    // Contend the per-user permit map too.
                    let permit = service
                        .acquire_per_user("550e8400-e29b-41d4-a716-446655440099")
                        .await
                        .expect("per-user permit");
                    drop(permit);
                }
            }));
        }

        let reader = {
            let service = service.clone();
            tokio::spawn(async move {
                for _ in 0..200 {
                    // One pass over the sessions and reader maps, concurrent with the writers.
                    let _ = service.session_snapshots().await;
                }
            })
        };

        let cleaner = {
            let service = service.clone();
            tokio::spawn(async move {
                for _ in 0..20 {
                    // Purges dirless entries; racing inserts not yet landed is the interleaving
                    // under test.
                    service.cleanup_expired().await.expect("cleanup");
                    tokio::task::yield_now().await;
                }
            })
        };

        let joined = tokio::time::timeout(std::time::Duration::from_secs(30), async {
            for handle in writers {
                handle.await.expect("writer task");
            }
            reader.await.expect("reader task");
            cleaner.await.expect("cleaner task");
        })
        .await;
        assert!(
            joined.is_ok(),
            "contended registry access must not deadlock"
        );

        // A final reset still drains every map, proving the contended passes left it consistent.
        let _ = service.reset_ephemeral_registry().await;
        assert!(lock_unpoisoned(&service.sessions).is_empty());
        assert!(lock_unpoisoned(&service.segment_readers).is_empty());
        assert!(lock_unpoisoned(&service.creation_locks).is_empty());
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

    #[test]
    fn burn_in_keeps_hardware_encoder_on_cpu_chain_while_unburned_keeps_gpu_ladder() {
        let vaapi = mariner_media::hardware::ladder_encoder_for_mechanism(
            mariner_media::hardware::Mechanism::Vaapi,
            0,
            mariner_media::hardware::OutputCodec::H264,
        )
        .expect("h264_vaapi")
        .with_gpu_ladder(true);
        assert!(vaapi.uses_gpu_ladder());

        let burned = encoder_for_burn_in(
            vaapi.clone(),
            Some(hls::HlsBurnIn::EmbeddedBitmap { stream_index: 2 }),
        );
        assert!(!burned.uses_gpu_ladder(), "burn-in must use the CPU chain");
        assert_eq!(burned.name, "h264_vaapi", "hardware encoder survives");
        assert!(burned.is_hardware());
        assert_eq!(burned.filter_suffix(), ",format=nv12,hwupload");

        let unburned = encoder_for_burn_in(vaapi.clone(), None);
        assert!(
            unburned.uses_gpu_ladder(),
            "non-burn sessions keep full GPU"
        );
        assert_eq!(unburned.name, vaapi.name);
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

        // A missing dir counts as idle so the orphaned transcode is reaped.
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

    /// Same as `register_test_session` with an explicit party id.
    async fn register_test_session_with_party(
        service: &HlsService,
        session_id: &str,
        owner: &str,
        library_id: &LibraryId,
        client_id: Option<&str>,
        party_id: Option<PartyId>,
    ) -> watch::Receiver<bool> {
        let (tx, rx) = watch::channel(false);
        let mut readers = lifecycle::ReaderTable::default();
        readers.attach(
            reader_key(owner, client_id),
            owner.to_string(),
            lifecycle::now(),
        );
        lock_unpoisoned(&service.sessions).insert(
            session_id.to_string(),
            SessionEntry {
                item_id: ItemId::new(),
                completed: false,
                producer_live: false,
                share_key: None,
                tiers: Vec::new(),
                delivered_mode: "sdr".to_owned(),
                readers,
                user_id: owner.to_string(),
                library_id: library_id.clone(),
                party_id,
                guest_token: None,
                started_at: std::time::Instant::now(),
                segments_served: 0,
                cancel: tx,
                transcode_pid: None,
                paused: false,
                pace_paused: false,
                budget_paused: false,
                last_segment_request: std::time::Instant::now(),
                reader_positions: HashMap::new(),
                last_grant_check: HashMap::new(),
            },
        );
        rx
    }

    /// Register a guest-owned test session (no ffmpeg) for the serving gate.
    async fn register_test_guest_session(
        service: &HlsService,
        session_id: &str,
        token: &str,
        library_id: &LibraryId,
    ) -> watch::Receiver<bool> {
        let (tx, rx) = watch::channel(false);
        let owner = guest_permit_key(token);
        let mut readers = lifecycle::ReaderTable::default();
        readers.attach(reader_key(&owner, None), owner.clone(), lifecycle::now());
        lock_unpoisoned(&service.sessions).insert(
            session_id.to_string(),
            SessionEntry {
                item_id: ItemId::new(),
                completed: false,
                producer_live: false,
                share_key: None,
                tiers: Vec::new(),
                delivered_mode: "sdr".to_owned(),
                readers,
                user_id: owner,
                library_id: library_id.clone(),
                party_id: None,
                guest_token: Some(token.to_string()),
                started_at: std::time::Instant::now(),
                segments_served: 0,
                cancel: tx,
                transcode_pid: None,
                paused: false,
                pace_paused: false,
                budget_paused: false,
                last_segment_request: std::time::Instant::now(),
                reader_positions: HashMap::new(),
                last_grant_check: HashMap::new(),
            },
        );
        rx
    }

    /// Party ops that mint canned sessions but forward completion to a real service, so the
    /// party sweep checks the same session the serving gate sees.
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
                        delivered_mode: "sdr".to_owned(),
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
        // `end_session` tears the dir down itself rather than delegating to the task, so a
        // completed dir does not linger to the TTL.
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
            !lock_unpoisoned(&service.sessions).contains_key(&session_id),
            "registry entry must be gone after end_session"
        );
    }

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
        // The raw signals the watchdog relies on: SIGSTOP puts the child in state T,
        // SIGCONT restores it.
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
        // An old last `.ts` request gets the transcode SIGSTOPped; a segment request
        // resumes it.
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
            let mut sessions = lock_unpoisoned(&service.sessions);
            let entry = sessions.get_mut(&session_id).expect("entry");
            entry.transcode_pid = Some(pid);
            entry.last_segment_request = std::time::Instant::now() - Duration::from_secs(60);
        }

        maybe_pause_transcode(&service.sessions, &session_id, Duration::from_secs(20)).await;

        assert!(
            wait_for_proc_state(pid, 'T').await,
            "stale session's transcode must be suspended"
        );
        assert!(lock_unpoisoned(&service.sessions)[&session_id].paused);

        // A segment request ticks the watchdog but does not resume: the task re-acquires
        // the slot first.
        service
            .note_segment_request(
                &session_id,
                "owner",
                &service.cache_dir().join(&session_id),
                "1080p/segment_000.ts",
            )
            .await;
        assert!(
            lock_unpoisoned(&service.sessions)[&session_id].paused,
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
        let per_user_sem = service.per_user_semaphore("550e8400-e29b-41d4-a716-446655440000");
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
        assert!(!lock_unpoisoned(&service.sessions)[&session_id].paused);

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
            let mut sessions = lock_unpoisoned(&service.sessions);
            let entry = sessions.get_mut(&session_id).expect("entry");
            entry.transcode_pid = Some(pid);
            // Fresh: last request within the grace → no suspend.
            entry.last_segment_request = std::time::Instant::now();
        }

        maybe_pause_transcode(&service.sessions, &session_id, Duration::from_secs(20)).await;
        assert!(!lock_unpoisoned(&service.sessions)[&session_id].paused);

        // Already paused → no double signal (flag stays, process untouched).
        {
            let mut sessions = lock_unpoisoned(&service.sessions);
            let entry = sessions.get_mut(&session_id).expect("entry");
            entry.last_segment_request = std::time::Instant::now() - Duration::from_secs(60);
            entry.paused = true;
        }
        maybe_pause_transcode(&service.sessions, &session_id, Duration::from_secs(20)).await;
        assert!(lock_unpoisoned(&service.sessions)[&session_id].paused);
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
        // Regression: a foreign DELETE must NOT drop the entry — that would close the cancel
        // channel and busy-spin the task's select.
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
            lock_unpoisoned(&service.sessions).contains_key(&session_id),
            "foreign DELETE must not deregister the session"
        );

        // The owner can still end it afterwards.
        service
            .end_session(&session_id, &test_user(owner), false)
            .await
            .expect("owner can still end the session");
        assert!(!lock_unpoisoned(&service.sessions).contains_key(&session_id));
    }

    #[tokio::test]
    async fn session_liveness_counts_only_live_transcodes() {
        // Completed entries linger for serving checks but must NOT count as active
        // playback, or the trickplay gate would defer generation long after playback ended.
        let (_tmp, cache) = test_cache_dir();
        let service = HlsService::new(cache, 3600, 1, 1);
        let session_id = uuid::Uuid::new_v4().to_string();
        let item_a = ItemId::new();
        let item_b = ItemId::new();
        register_test_session(&service, &session_id, "owner", &test_library_id(), None).await;
        // Pin the registered entry's item so the assertions are deterministic.
        lock_unpoisoned(&service.sessions)
            .get_mut(&session_id)
            .unwrap()
            .item_id = item_a.clone();

        assert_eq!(service.active_sessions(), 1);
        assert!(service.is_item_active(&item_a));
        assert!(!service.is_item_active(&item_b));

        // Transcode finished (entry lingers for serving): liveness drops.
        lock_unpoisoned(&service.sessions)
            .get_mut(&session_id)
            .unwrap()
            .completed = true;
        assert_eq!(service.active_sessions(), 0);
        assert!(!service.is_item_active(&item_a));
        assert!(
            lock_unpoisoned(&service.sessions).contains_key(&session_id),
            "completed entries stay for serving/ownership checks"
        );
    }

    fn test_share_key() -> SessionShareKey {
        SessionShareKey::new(
            ShareScope::Solo,
            ItemId::new(),
            SourceIdentity {
                modified_ms: 0,
                size: 0,
            },
            0.0,
            &[],
            mariner_media::hls::HlsAudioMode::Reencode("aac"),
            mariner_media::hardware::OutputCodec::H264,
            &ColorPlan::LegacySdr,
            None,
        )
    }

    /// Register an attachable live producer: `producer_live` makes teardown task-owned, the
    /// share key makes it joinable.
    async fn register_shared_test_session(
        service: &HlsService,
        session_id: &str,
        key: SessionShareKey,
        owner: &str,
        client_id: &str,
    ) -> watch::Receiver<bool> {
        let (tx, rx) = watch::channel(false);
        let mut readers = lifecycle::ReaderTable::default();
        readers.attach(
            reader_key(owner, Some(client_id)),
            owner.to_string(),
            lifecycle::now(),
        );
        lock_unpoisoned(&service.sessions).insert(
            session_id.to_string(),
            SessionEntry {
                item_id: ItemId::new(),
                completed: false,
                producer_live: true,
                share_key: Some(key),
                tiers: Vec::new(),
                delivered_mode: "sdr".to_owned(),
                readers,
                user_id: owner.to_string(),
                library_id: test_library_id(),
                party_id: None,
                guest_token: None,
                started_at: std::time::Instant::now(),
                segments_served: 0,
                cancel: tx,
                transcode_pid: None,
                paused: false,
                pace_paused: false,
                budget_paused: false,
                last_segment_request: std::time::Instant::now(),
                reader_positions: HashMap::new(),
                last_grant_check: HashMap::new(),
            },
        );
        rx
    }

    #[tokio::test]
    async fn starting_a_session_detaches_only_the_same_clients_previous_session() {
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
        let _alice_tab2_rx = register_test_session(
            &service,
            "alice-tab2",
            alice,
            &test_library_id(),
            Some("tab-2"),
        )
        .await;
        let _bob_rx =
            register_test_session(&service, "bob-tab1", bob, &test_library_id(), Some("tab-1"))
                .await;

        // Alice's tab-1 start detaches her from the old producer (no live producer, so
        // immediate teardown); other tabs and users are untouched.
        service
            .detach_client_from_previous_sessions(
                &reader_key(alice, Some("tab-1")),
                &test_share_key(),
            )
            .await;
        assert!(
            alice_tab1_rx.changed().await.is_ok(),
            "alice's tab-1 session must be cancelled"
        );
        assert!(*alice_tab1_rx.borrow());
        assert!(
            !lock_unpoisoned(&service.sessions).contains_key("alice-tab1"),
            "the replaced entry is gone"
        );
        assert!(
            lock_unpoisoned(&service.sessions).contains_key("alice-tab2"),
            "alice's other tab must stay alive"
        );
        assert!(
            lock_unpoisoned(&service.sessions).contains_key("bob-tab1"),
            "bob's session must stay alive"
        );

        // A start with no client identity detaches nothing.
        register_test_session(&service, "anonymous", alice, &test_library_id(), None).await;
        service
            .detach_client_from_previous_sessions(&reader_key(alice, None), &test_share_key())
            .await;
        assert!(
            lock_unpoisoned(&service.sessions).contains_key("anonymous"),
            "anonymous sessions are left alone"
        );
    }

    #[tokio::test]
    async fn a_second_client_attaches_to_the_same_producer_and_refcounts_it() {
        // Two clients on the same share key join ONE producer; teardown follows the last
        // reader's grace, not an immediate kill.
        use std::time::Duration;
        let (_tmp, cache) = test_cache_dir();
        let service = HlsService::new(cache, 3600, 1, 1);
        let key = test_share_key();
        let alice = "550e8400-e29b-41d4-a716-446655440000";
        let bob = "550e8400-e29b-41d4-a716-446655440001";
        let _rx =
            register_shared_test_session(&service, "shared", key.clone(), alice, "tab-a").await;

        // Bob finds the live producer and attaches: same session, two readers.
        let info = service
            .try_attach_session(&key, &reader_key(bob, Some("tab-b")), bob)
            .await
            .expect("attach is not refused")
            .expect("a live producer with the same key is attachable");
        assert_eq!(info.session_id, "shared");
        assert_eq!(service.session_reader_count("shared").await, 2);

        // Alice leaves: the producer keeps running for Bob.
        service
            .end_session_with_client("shared", &test_user(alice), false, Some("tab-a"))
            .await
            .expect("an attached reader may detach");
        assert!(
            lock_unpoisoned(&service.sessions).contains_key("shared"),
            "the producer survives while a reader remains"
        );
        assert_eq!(service.session_reader_count("shared").await, 1);
        assert!(
            !last_reader_should_reap(&service.sessions, "shared", Duration::ZERO, Duration::ZERO)
                .await,
            "one reader still holds it"
        );

        // Bob leaves: refcount hits zero and the grace starts; the task's reader arm reaps
        // the entry.
        service
            .end_session_with_client("shared", &test_user(bob), false, Some("tab-b"))
            .await
            .expect("the last reader may detach");
        assert_eq!(service.session_reader_count("shared").await, 0);
        assert!(
            lock_unpoisoned(&service.sessions).contains_key("shared"),
            "a live producer is left for its task to reap after the grace"
        );
        assert!(
            last_reader_should_reap(&service.sessions, "shared", Duration::ZERO, Duration::ZERO)
                .await,
            "the last reader's departure starts the grace clock"
        );
        assert!(
            !lock_unpoisoned(&service.sessions).contains_key("shared"),
            "the reaped entry can no longer be attached to"
        );
    }

    #[tokio::test]
    async fn last_reader_never_reaps_a_party_session() {
        // Party lifecycle is presence-owned: the refcount arm must never cancel a room's
        // producer.
        use std::time::Duration;
        let (_tmp, cache) = test_cache_dir();
        let service = HlsService::new(cache, 3600, 1, 1);
        let _rx = register_test_session_with_party(
            &service,
            "party",
            "owner",
            &test_library_id(),
            None,
            Some(PartyId::new()),
        )
        .await;
        {
            let mut sessions = lock_unpoisoned(&service.sessions);
            let entry = sessions.get_mut("party").expect("entry");
            entry.producer_live = true;
            entry.readers.detach_user("owner", lifecycle::now());
        }
        assert!(
            !last_reader_should_reap(&service.sessions, "party", Duration::ZERO, Duration::ZERO)
                .await,
            "a party producer is not refcount-cancelled"
        );
        assert!(
            lock_unpoisoned(&service.sessions).contains_key("party"),
            "the party entry survives"
        );
    }

    #[tokio::test]
    async fn a_reader_never_sees_another_session_through_attachment() {
        // The gate admits an attached reader of a shared session — and only an attached one.
        let (_tmp, cache) = test_cache_dir();
        let service = HlsService::new(cache, 3600, 1, 1);
        let db = crate::test_support::test_db().await;
        let alice = crate::test_support::seed_user(&db.handle, "alice", false).await;
        let bob = crate::test_support::seed_user(&db.handle, "bob", false).await;
        let outsider = crate::test_support::seed_user(&db.handle, "outsider", false).await;
        let lib = crate::test_support::seed_library(
            &db.handle,
            "SharedLib",
            mariner_db::models::library::LibraryType::Movie,
            "",
        )
        .await;
        for user in [&alice, &bob, &outsider] {
            mariner_db::models::user_library::grant(&db.handle, user.id.clone(), lib.id.clone())
                .await
                .expect("grant");
        }

        let key = test_share_key();
        let _rx = register_shared_test_session(
            &service,
            &uuid::Uuid::new_v4().to_string(),
            key.clone(),
            alice.id.as_str(),
            "tab-a",
        )
        .await;
        let session_id = lock_unpoisoned(&service.sessions)
            .keys()
            .next()
            .expect("session")
            .clone();
        // Pin the session to the seeded library.
        lock_unpoisoned(&service.sessions)
            .get_mut(&session_id)
            .expect("entry")
            .library_id = lib.id.clone();

        service
            .try_attach_session(
                &key,
                &reader_key(bob.id.as_str(), Some("tab-b")),
                bob.id.as_str(),
            )
            .await
            .expect("attach is not refused")
            .expect("bob attaches to the live producer");
        assert!(
            service
                .session_owner(&db.pool, &session_id, &alice.id, false)
                .await,
            "the owner serves"
        );
        assert!(
            service
                .session_owner(&db.pool, &session_id, &bob.id, false)
                .await,
            "an attached reader serves the shared producer"
        );
        assert!(
            !service
                .session_owner(&db.pool, &session_id, &outsider.id, false)
                .await,
            "a granted but never-attached user is denied"
        );
    }

    #[tokio::test]
    async fn session_owner_rechecks_the_library_grant_after_revocation() {
        // A revoked grant must cut an ongoing session off, so the UUID alone cannot keep
        // serving. The re-check is throttled per window, so revocation lands within one.
        let db = crate::test_support::test_db().await;
        let (_tmp, cache) = test_cache_dir();
        let service = HlsService::new(cache, 3600, 1, 1);
        let user = crate::test_support::seed_user(&db.handle, "viewer", false).await;
        let lib = crate::test_support::seed_library(
            &db.handle,
            "RevocableLib",
            mariner_db::models::library::LibraryType::Movie,
            "",
        )
        .await;
        let session_id = uuid::Uuid::new_v4().to_string();
        let _rx =
            register_test_session(&service, &session_id, user.id.as_str(), &lib.id, None).await;

        // No grant yet → denied; the first request always performs a real check.
        assert!(
            !service
                .session_owner(&db.pool, &session_id, &user.id, false)
                .await,
            "no grant means no serving"
        );

        // Grant → serving allowed.
        mariner_db::models::user_library::grant(&db.handle, user.id.clone(), lib.id.clone())
            .await
            .expect("grant");
        assert!(
            service
                .session_owner(&db.pool, &session_id, &user.id, false)
                .await,
            "granted user may serve the session"
        );

        // Revoked mid-session: within the window the cached decision stands (that is the
        // throttle); after it, the real re-check cuts the session off.
        mariner_db::models::user_library::revoke(&db.handle, user.id.clone(), lib.id)
            .await
            .expect("revoke");
        assert!(
            service
                .session_owner(&db.pool, &session_id, &user.id, false)
                .await,
            "within the re-check window the cached decision stands (throttle)"
        );
        {
            let mut sessions = lock_unpoisoned(&service.sessions);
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
        // A denied re-check is never cached, so the session stays cut off rather than served
        // once per window.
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
        // A suspended party transcode resumes only while the room is playing; a member
        // joining a paused room only needs existing segments.
        assert!(
            !party_resume_allowed(Some(false)),
            "paused room: transcode stays suspended"
        );
        assert!(
            party_resume_allowed(Some(true)),
            "playing room: request-driven resume"
        );
        // Solo sessions keep request-driven resume: no room, no party gate.
        assert!(party_resume_allowed(None), "no room: allow");
    }

    #[tokio::test]
    async fn party_session_serves_participants_and_rechecks_each_grants() {
        // Party serving: any current participant serves, non-participants do not, and the
        // re-check runs per participant so one member's fresh check cannot mask another's
        // revoked grant.
        use crate::services::party::{PartyActor, PartyService};
        let db = crate::test_support::test_db().await;
        let registry = PartyRegistry::default();

        let alice = crate::test_support::seed_user(&db.handle, "alice", false).await;
        let mom = crate::test_support::seed_user(&db.handle, "mom", false).await;
        let outsider = crate::test_support::seed_user(&db.handle, "outsider", false).await;
        let lib = crate::test_support::seed_library(
            &db.handle,
            "PartyLib",
            mariner_db::models::library::LibraryType::Movie,
            "",
        )
        .await;
        let item = crate::test_support::seed_media_item(&db.handle, &lib.id, "/movies/p.mkv").await;
        mariner_db::models::user_library::grant(&db.handle, alice.id.clone(), lib.id.clone())
            .await
            .expect("grant alice");
        mariner_db::models::user_library::grant(&db.handle, mom.id.clone(), lib.id.clone())
            .await
            .expect("grant mom");
        mariner_db::models::user_library::grant(&db.handle, outsider.id.clone(), lib.id.clone())
            .await
            .expect("grant outsider");

        // A real party with alice + mom seated (create/join need no ops).
        let parties = PartyService::new(db.pool.clone(), registry.clone());
        let actor = |uid: &crate::UserId| PartyActor {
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

        // Revoke ALICE only: after the window she is cut off while MOM keeps serving (the
        // check is per participant).
        mariner_db::models::user_library::revoke(&db.handle, alice.id.clone(), lib.id.clone())
            .await
            .expect("revoke alice");
        // Force alice's own window stale.
        {
            let mut sessions = lock_unpoisoned(&service.sessions);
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
            let mut sessions = lock_unpoisoned(&service.sessions);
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
        // MOM's fresh check must not stand in for ALICE: her own key is stale, so her next
        // request really re-checks and stays cut off.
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
        // The party ends by presence, never encoder exit: membership stays resolvable and
        // the completed dir serves its tail until the last member leaves, when teardown ends
        // the session.
        use crate::services::party::{PartyActor, PartyService};
        let db = crate::test_support::test_db().await;
        let registry = PartyRegistry::default();

        let alice = crate::test_support::seed_user(&db.handle, "alice", false).await;
        let mom = crate::test_support::seed_user(&db.handle, "mom", false).await;
        let outsider = crate::test_support::seed_user(&db.handle, "outsider", false).await;
        let lib = crate::test_support::seed_library(
            &db.handle,
            "PartyLib",
            mariner_db::models::library::LibraryType::Movie,
            "",
        )
        .await;
        let item =
            crate::test_support::seed_media_item(&db.handle, &lib.id, "/movies/tail.mkv").await;
        for user in [&alice, &mom, &outsider] {
            mariner_db::models::user_library::grant(&db.handle, user.id.clone(), lib.id.clone())
                .await
                .expect("grant");
        }

        let actor = |uid: &crate::UserId| PartyActor {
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
        // Register the ops' minted id in the serving service so completion hits the real
        // entry.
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
            let mut sessions = lock_unpoisoned(&service.sessions);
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
        //..and a granted-but-never-seated user never does.
        assert!(
            !service
                .session_owner(&db.pool, &session_id, &outsider.id, false)
                .await,
            "an outsider never serves the tail"
        );

        // The last member leaving tears the room down (and ends the session); with no room,
        // membership no longer resolves.
        parties
            .leave(&actor(&mom.id), &party.id, &playback)
            .await
            .expect("mom leaves");
        parties
            .leave(&actor(&alice.id), &party.id, &playback)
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
        // Broken wiring (no shared registry) must fail closed, not serve non-admins.
        let db = crate::test_support::test_db().await;
        let alice = crate::test_support::seed_user(&db.handle, "alice", false).await;
        let (_tmp, cache) = test_cache_dir();
        let service = HlsService::new(cache, 3600, 1, 1);
        let session_id = uuid::Uuid::new_v4().to_string();
        let _rx = register_test_session_with_party(
            &service,
            &session_id,
            alice.id.as_str(),
            &crate::LibraryId::new(),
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

    #[test]
    fn map_subtitle_burn_error_preserves_file_missing() {
        let err = map_subtitle_burn_error(crate::services::SubtitleServiceError::FileMissing(
            "item-1".into(),
        ));
        assert!(
            matches!(err, HlsServiceError::SubtitleFileMissing(id) if id == "item-1"),
            "FileMissing must stay distinct from ItemNotFound"
        );
        let item_err = map_subtitle_burn_error(
            crate::services::SubtitleServiceError::ItemNotFound("item-2".into()),
        );
        assert!(matches!(item_err, HlsServiceError::ItemNotFound(id) if id == "item-2"));
    }

    #[tokio::test]
    async fn guest_session_owner_binds_serving_to_the_token() {
        let (_tmp, cache) = test_cache_dir();
        let service = HlsService::new(cache, 3600, 1, 1);
        let session_id = uuid::Uuid::new_v4().to_string();
        register_test_guest_session(&service, &session_id, "tok-a", &test_library_id()).await;

        assert!(
            service.guest_session_owner(&session_id, "tok-a").await,
            "the owning token serves its session"
        );
        assert!(
            !service.guest_session_owner(&session_id, "tok-b").await,
            "a different token must not serve another link's session"
        );
        assert!(
            !service
                .guest_session_owner("no-such-session", "tok-a")
                .await,
            "an unknown session denies serving"
        );
    }

    #[tokio::test]
    async fn end_guest_session_requires_the_owning_token() {
        let (_tmp, cache) = test_cache_dir();
        let service = HlsService::new(cache, 3600, 1, 1);
        let session_id = uuid::Uuid::new_v4().to_string();
        let _rx =
            register_test_guest_session(&service, &session_id, "tok-a", &test_library_id()).await;

        // A foreign token cannot end the session (reported as not found).
        assert!(
            service
                .end_guest_session(&session_id, "tok-b")
                .await
                .is_err()
        );
        assert!(
            service.guest_session_owner(&session_id, "tok-a").await,
            "the foreign end attempt must not remove the session"
        );

        // The owning token can.
        service
            .end_guest_session(&session_id, "tok-a")
            .await
            .expect("owner token ends its session");
        assert!(
            !service.guest_session_owner(&session_id, "tok-a").await,
            "the entry is removed after ending"
        );
    }

    #[tokio::test]
    async fn completed_session_attaches_per_codec_and_survives_last_reader_grace() {
        let (_tmp, cache) = test_cache_dir();
        let service = HlsService::new(cache, 3600, 1, 1);
        let alice = "550e8400-e29b-41d4-a716-446655440010";
        let key = test_share_key();
        let _rx =
            register_shared_test_session(&service, "shared", key.clone(), alice, "tab-a").await;
        {
            let mut sessions = lock_unpoisoned(&service.sessions);
            let entry = sessions.get_mut("shared").expect("entry");
            entry.completed = true;
            entry.producer_live = false;
        }

        // The last reader leaves a completed entry inside the teardown grace.
        service
            .end_session_with_client("shared", &test_user(alice), false, Some("tab-a"))
            .await
            .expect("detach reader");
        assert!(
            lock_unpoisoned(&service.sessions).contains_key("shared"),
            "completed output survives the last reader inside teardown grace"
        );
        assert_eq!(service.session_reader_count("shared").await, 0);

        // A second viewer attaches to the completed output without spawning.
        let info = service
            .try_attach_session(&key, "bob:tab-b", "bob")
            .await
            .expect("attach succeeds")
            .expect("completed entry matches the share key");
        assert_eq!(info.session_id, "shared");
        assert_eq!(service.session_reader_count("shared").await, 1);
        assert_eq!(
            lock_unpoisoned(&service.sessions)["shared"]
                .reader_positions
                .get("bob"),
            Some(&0.0)
        );
    }

    #[tokio::test]
    async fn session_budget_evicts_only_consumed_segments_before_graced_cutoff() {
        let (_tmp, cache) = test_cache_dir();
        let service =
            HlsService::new(cache, 3600, 1, 1).with_supervisor_limits(HlsSupervisorLimits {
                max_session_bytes: 1_000,
                seek_back_grace_seconds: 60,
                producer_stall_timeout_seconds: 300,
                ..HlsSupervisorLimits::default()
            });
        let session_id = uuid::Uuid::new_v4().to_string();
        let dir = service.cache_dir().join(&session_id);
        for tier in ["1080p", "720p"] {
            let tier_dir = dir.join(tier);
            std::fs::create_dir_all(&tier_dir).unwrap();
            let mut playlist = String::from("#EXTM3U\n#EXT-X-VERSION:3\n");
            for index in 0..21 {
                let name = format!("segment_{index:03}.ts");
                std::fs::write(tier_dir.join(&name), vec![0u8; 100]).unwrap();
                playlist.push_str(&format!("#EXTINF:6.0,\n{name}\n"));
            }
            playlist.push_str("#EXT-X-ENDLIST\n");
            std::fs::write(tier_dir.join("playlist.m3u8"), playlist).unwrap();
        }
        let _rx =
            register_shared_test_session(&service, &session_id, test_share_key(), "owner", "tab")
                .await;
        {
            let mut sessions = lock_unpoisoned(&service.sessions);
            sessions
                .get_mut(&session_id)
                .unwrap()
                .reader_positions
                .insert("owner".to_string(), 120.0);
        }

        service.enforce_budgets().await;

        // y=120, SEGMA=60 -> cutoff 60s: segment ends 6..60 are evicted across both
        // tiers; segment ends 66..126 stay despite being above the byte target.
        for tier in ["1080p", "720p"] {
            for index in 0..10 {
                assert!(
                    !dir.join(tier)
                        .join(format!("segment_{index:03}.ts"))
                        .exists(),
                    "{tier} segment {index} should be evicted"
                );
            }
            for index in 10..21 {
                assert!(
                    dir.join(tier)
                        .join(format!("segment_{index:03}.ts"))
                        .exists(),
                    "{tier} segment {index} is inside the seek-back grace"
                );
            }
        }
    }

    #[tokio::test]
    async fn global_budget_evicts_least_recently_used_completed_directory() {
        let (_tmp, cache) = test_cache_dir();
        let service =
            HlsService::new(cache, 3600, 1, 1).with_supervisor_limits(HlsSupervisorLimits {
                max_cache_bytes: 150,
                producer_stall_timeout_seconds: 300,
                ..HlsSupervisorLimits::default()
            });
        let old_id = uuid::Uuid::new_v4().to_string();
        let new_id = uuid::Uuid::new_v4().to_string();
        for (id, old) in [(&old_id, true), (&new_id, false)] {
            let dir = service.cache_dir().join(id);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("segment.ts"), vec![0u8; 90]).unwrap();
            let _rx = register_test_session(&service, id, "owner", &test_library_id(), None).await;
            let mut sessions = lock_unpoisoned(&service.sessions);
            let entry = sessions.get_mut(id).expect("entry");
            entry.completed = true;
            entry.producer_live = false;
            if old {
                let when = std::time::Instant::now() - Duration::from_secs(60);
                entry.started_at = when;
                entry.last_segment_request = when;
            }
        }
        // Drop the registered readers, as completed outputs waiting for reuse have none.
        for id in [&old_id, &new_id] {
            lock_unpoisoned(&service.sessions)
                .get_mut(id)
                .unwrap()
                .readers
                .detach_user("owner", lifecycle::now());
        }

        service.enforce_budgets().await;

        assert!(
            !service.cache_dir().join(&old_id).exists(),
            "the LRU completed directory is evicted whole"
        );
        assert!(
            service.cache_dir().join(&new_id).exists(),
            "the newer completed directory remains"
        );
        assert!(!lock_unpoisoned(&service.sessions).contains_key(&old_id));
        assert!(lock_unpoisoned(&service.sessions).contains_key(&new_id));
    }
}
