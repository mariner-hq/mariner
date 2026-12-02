//! HLS service — adaptive bitrate session orchestration.
//!
//! One business capability: orchestrate HLS transcoding sessions — create
//! session directories, spawn per-session ffmpeg processes with the fixed
//! rendition ladder, and manage session lifecycle (cleanup).
//!
//! Reuses the shared encoder mappings for video/audio codec selection and
//! NVENC hardware-acceleration fallback.

use crate::PartyId;
use crate::events::{EventBus, StreamStarted};
use crate::parental::ContentRestriction;
use crate::services::access;
use crate::services::parental::assert_item_viewable;
use crate::services::party::PartyRegistry;
use crate::services::{
    PlaybackService, PlaybackSessionOptions, ServiceError, StreamError, StreamMetadata,
    StreamService,
};
use crate::{ItemId, LibraryId, UserId};
use mariner_db::models::error::ModelError;
use mariner_db::models::{media_item, technical_info};
use mariner_media::hardware::LadderEncoder;
use mariner_media::hls::session_has_playable_content;
use mariner_media::hls::{self, HlsError, RenditionTier};
use mariner_media::probe;
use mariner_media::transcode::{audio_encoder_for, video_encoder_for};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use thiserror::Error;
use tokio::sync::{Mutex as AsyncMutex, OwnedSemaphorePermit, Semaphore, watch};

mod lifecycle;
use lifecycle::{SessionShareKey, ShareScope, SourceIdentity, reader_key};

// The API boundary may not depend on `mariner-media` directly, so the HLS
// session-path guard is re-exported here for the route layer.
pub use mariner_media::hls::resolve_session_file_path;
// Segment-completeness verification (R3e) lives with the session-dir rules;
// re-exported so the serving route does not depend on `mariner-media`.
pub use mariner_media::hls::segment_is_complete;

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

/// Who an HLS session belongs to, as reported by the admin diagnostics view.
///
/// Never carries a share token: a guest session reports only that it is a
/// guest session (the token is a bearer credential and stays server-side).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HlsSessionScope {
    /// An authenticated user's session.
    User {
        /// The owning user (the session's permit/owner key).
        user_id: String,
    },
    /// A party-owned session.
    Party {
        /// The party room the session serves.
        party_id: PartyId,
    },
    /// A share-token guest session.
    Guest,
}

/// The source revision an HLS session was minted against (the same
/// mtime+size identity the remux cache key uses).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HlsSourceIdentity {
    /// Source modification time in seconds since the Unix epoch.
    pub modified_unix_secs: i64,
    /// Source length in bytes.
    pub size_bytes: u64,
}

/// A read-only snapshot of one HLS session — the admin diagnostics view's
/// input. It is a copy of the registry entry's facts (no handle, no token, no
/// path), so reading it can never perturb the session.
#[derive(Debug, Clone, PartialEq)]
pub struct HlsSessionSnapshot {
    /// The session UUID.
    pub session_id: String,
    /// The item being transcoded.
    pub item_id: ItemId,
    /// The library the session's item belongs to.
    pub library_id: LibraryId,
    /// Who the session serves.
    pub scope: HlsSessionScope,
    /// The transcode finished; the entry is lingering only to serve the tail
    /// (or for ownership checks) until the TTL cleanup reaps it.
    pub completed: bool,
    /// A live unpaused producer holds the global + per-user transcode permits
    /// (a suspended transcode releases both, M5).
    pub holds_transcode_slot: bool,
    /// Whether the transcode is currently SIGSTOPped by the pause watchdog.
    pub paused: bool,
    /// The transcode child's OS pid, when one is still running.
    pub transcode_pid: Option<u32>,
    /// Attached readers (tabs/devices) sharing this producer.
    pub reader_count: usize,
    /// Segment-reader permits currently held (bounded by
    /// [`MAX_SEGMENT_READERS_PER_SESSION`]).
    pub segment_readers_in_flight: u32,
    /// `.ts` segments served since the session was minted.
    pub segments_served: u64,
    /// The source revision the session encodes, when it was minted from a
    /// real start (test-registered entries may lack it).
    pub source: Option<HlsSourceIdentity>,
    /// The playback anchor the transcode starts at (seconds).
    pub start_seconds: f64,
    /// The active rendition tier names (`"1080p"`, `"720p"`, …).
    pub tier_names: Vec<String>,
    /// The ladder's audio handling: `Some(true)` = bitstream passthrough,
    /// `Some(false)` = re-encoded AAC, `None` = unknown (test entries).
    pub audio_passthrough: Option<bool>,
    /// The ladder's output video codec (`"h264"` / `"hevc"` / `"av1"`).
    pub output_codec: Option<&'static str>,
    /// When the session was registered.
    pub started_at: std::time::Instant,
    /// The latest serving activity: the newest `.ts` request, reader attach,
    /// or the session start, whichever is most recent.
    pub last_activity_at: std::time::Instant,
}

/// Test-only fixture for
/// [`HlsService::register_test_session_for_diagnostics`] — never present in a
/// production build.
#[cfg(any(test, feature = "test-utils"))]
#[derive(Debug, Clone)]
pub struct HlsTestSessionSeed {
    /// The session UUID to register.
    pub session_id: String,
    /// The item being "transcoded".
    pub item_id: ItemId,
    /// The item's library.
    pub library_id: LibraryId,
    /// Who the session serves.
    pub scope: HlsSessionScope,
    /// Whether the transcode has finished (completed entries are reaped later).
    pub completed: bool,
    /// Whether a producer is considered live.
    pub producer_live: bool,
    /// Whether the pause watchdog suspended it.
    pub paused: bool,
    /// A fake child pid.
    pub transcode_pid: Option<u32>,
    /// How many readers to attach.
    pub reader_count: usize,
    /// The served-segment counter value.
    pub segments_served: u64,
    /// The source revision to report (`None` = test entry without one).
    pub source: Option<HlsSourceIdentity>,
    /// The playback anchor in seconds.
    pub start_seconds: f64,
}

/// Who wants to play what — the request context for
/// [`HlsService::start_playback_session`] (: a cohesive object instead
/// of a growing argument list, mirroring how browse/stream take viewer+admin).
#[derive(Debug, Clone)]
pub struct PlaybackRequest {
    /// The media item to stream.
    pub item_id: ItemId,
    /// The authenticated user starting playback.
    pub user_id: UserId,
    /// Admin bypass for the library-grant check.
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

/// Who an HLS session belongs to. User sessions are owner-or-admin;
/// guest sessions are bound to a share token (the token is re-validated at
/// the API layer on every serve request, so revocation cuts playback off on
/// the next request). A guest has no account and no per-user playback state
/// (design decision, same as guest direct streaming).
#[derive(Debug, Clone)]
pub enum HlsSessionOwner {
    /// An authenticated user's session.
    User {
        /// The user who started the session.
        user_id: UserId,
        /// The library the session's item belongs to.
        library_id: LibraryId,
    },
    /// A share-token guest's session.
    Guest {
        /// The share token that authorizes the session.
        token: String,
        /// The library the session's item belongs to.
        library_id: LibraryId,
    },
}

impl HlsSessionOwner {
    /// The item's library — re-checked against the requester's grants (users)
    /// or the token scope (guests) at serve time.
    fn library_id(&self) -> &LibraryId {
        match self {
            HlsSessionOwner::User { library_id, .. }
            | HlsSessionOwner::Guest { library_id, .. } => library_id,
        }
    }

    /// The session identity stored on [`SessionEntry::user_id`] and used for
    /// the per-user transcode permit + same-client replacement. Guests use a
    /// token-scoped key so one share link shares one cap and never consumes a
    /// real user's allowance.
    fn owner_key(&self) -> String {
        match self {
            HlsSessionOwner::User { user_id, .. } => user_id.as_str().to_string(),
            HlsSessionOwner::Guest { token, .. } => guest_permit_key(token),
        }
    }

    /// The share token for a guest session, `None` for a user session.
    fn guest_token(&self) -> Option<&str> {
        match self {
            HlsSessionOwner::User { .. } => None,
            HlsSessionOwner::Guest { token, .. } => Some(token),
        }
    }
}

/// Errors from the HLS service layer.
#[derive(Error, Debug)]
#[non_exhaustive]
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

    /// The shared producer's reader table is full of other accounts; retry
    /// shortly rather than evicting another viewer's lease.
    #[error("too many viewers are attached to this HLS session")]
    ReaderLimitReached,

    /// The process is shutting down and must not start another producer.
    #[error("the server is shutting down")]
    ShuttingDown,

    /// No live session with this id — or it belongs to another user.
    #[error("HLS session not found: {0}")]
    SessionNotFound(String),

    /// The source file could not be statted when the session was minted
    /// (or changed/disappeared while it played). Surfaces as a 404 so the
    /// client can fall back down the playback ladder (remux → transcode).
    #[error("HLS source is unavailable: {0}")]
    SourceUnavailable(String),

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

/// How long a freshly spawned transcode gets to produce its master playlist
/// or exit before the service gives up on the startup verdict.
///
/// This is the ONE bound for both jobs: confirming the stage is healthy
/// (master written) and catching a hardware stage that died at startup. The
/// wait returns the moment the master playlist lands — ffmpeg writes it only
/// after the first segment is encoded — so a healthy hardware session costs
/// ~first-segment time, not this window. Only a session that signals neither
/// (a hung process, or a first segment slower than this) waits the whole
/// budget and then hands off to the client's manifest poll. A broken encoder
/// fails in well under a second, so this leaves a 2x+ margin.
const STARTUP_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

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
    if start >= probed_duration - NEAR_END_ANCHOR_GUARD_S
        && let Some(video_end) = video_end
    {
        capped = capped.min((video_end - END_RUNWAY_S).max(0.0));
    }
    capped
}

/// Absolute bound on a requested start (seeking past the end only makes ffmpeg
/// fail fast; a pathological value like 1e308 would build a huge `-ss` arg).
const MAX_HLS_START_SECONDS: f64 = 10.0 * 365.25 * 24.0 * 3600.0;

/// Resolve the effective transcode anchor for a start request: clamp to the
/// absolute max, then (when the duration is known) to the container/video end
/// via [`clamp_session_start`]. Shared by user and guest session starts.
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

/// Anchor back-off step for the zero-content retry (see `start_session`): a
/// dead anchor (past the video's last frame) is pulled back by this much and
/// the session respawned until real content is produced.
const ANCHOR_BACKOFF_S: f64 = 10.0;

/// How many zero-content anchor back-offs run before the session is kept as-is
/// (an anchor at 0 producing nothing is a genuinely broken source).
const MAX_ANCHOR_BACKOFFS: u32 = 6;

/// How long a paused player may go without a segment request before the
/// transcode is suspended (SIGSTOP, Fix A). Default matches the config
/// default; the pause watchdog (WI-2) consumes it.
const DEFAULT_PAUSE_GRACE_SECONDS: u64 = 20;

/// Source audio codecs the ladder copies instead of re-encoding to AAC
///  — mirrors the config default (EMPTY by default since
/// Issue 12: ac3/eac3 passthrough is unplayable on desktop Chrome, so the
/// feature stays off unless the deploy explicitly whitelists codecs for
/// Safari/TV clients).
fn default_hls_audio_passthrough_codecs() -> Vec<String> {
    Vec::new()
}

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

/// How often a live session's library grant is re-checked against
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

/// How often the session task checks the last-reader grace clock (R3a).
/// Finer than the 5 s pause tick so a reader that explicitly disconnected is
/// reaped promptly instead of waiting out the 180 s idle watchdog.
const READER_CHECK_INTERVAL: std::time::Duration = std::time::Duration::from_secs(1);

/// How long a session with zero attached readers survives before its producer
/// is cancelled (R3a). This covers an explicit DELETE and a same-client
/// re-attach elsewhere: long enough for a reload to reclaim the producer,
/// short enough that a closed tab does not pin a transcode slot.
const DEFAULT_LAST_READER_GRACE_SECONDS: u64 = 3;

/// How often the session task re-stats the source to detect a replacement or
/// removal (R3d). Short enough that a vanished mount fails playback quickly
/// instead of encoding stale bytes for the whole teardown grace.
const SOURCE_CHECK_INTERVAL: std::time::Duration = std::time::Duration::from_secs(5);

/// Maximum number of segment reads a single session may have in flight at
/// once (R3b). hls.js uses one segment loader (+ a prefetch/ABR probe), so a
/// handful is generous; the cap stops a stuck or malicious client from
/// opening unbounded concurrent file streams against one session.
const MAX_SEGMENT_READERS_PER_SESSION: usize = 4;

/// How long one segment/chunk write may go without the response consuming
/// bytes before the reader is considered stalled and the body is aborted
/// (R3b). A healthy client drains a 2–4 MB segment in well under this.
const DEFAULT_SEGMENT_STALL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// Why the session-lifetime task killed a transcode before it finished.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Abort {
    /// The session dir went idle (abandoned player).
    Idle,
    /// The client asked to end the session (`DELETE /hls/{session_id}`).
    Cancelled,
    /// The last reader left and re-attached nothing within the grace (R3a).
    LastReader,
    /// The source's mtime/size changed or it disappeared (R3d).
    SourceLost,
    /// The process is shutting down (R1): stop accepting, stop the producer,
    /// and do not spend the shutdown budget unlinking a cache dir.
    Shutdown,
}

/// Take a registry map's `std::sync::Mutex`, recovering a poisoned guard.
///
/// Every registry critical section here is synchronous and touches only
/// plain in-memory data (session entries, permit maps, semaphore handles), so
/// a panic cannot leave the map half-mutated: recovering the guard keeps the
/// service usable instead of poisoning every later session op, and avoids an
/// `unwrap()` outside tests. No guard returned here may cross an `.await` —
/// the caller clones/extracts under it and awaits after the block (enforced by
/// `clippy::await_holding_lock`).
fn lock_unpoisoned<T>(map: &Mutex<T>) -> MutexGuard<'_, T> {
    map.lock().unwrap_or_else(PoisonError::into_inner)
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
    /// Whether a ffmpeg process is still running and this entry's session
    /// task owns its teardown (R3a). Completed/lingering or test-registered
    /// entries are `false`: a last-reader detach tears those down
    /// synchronously, while a live producer's teardown is left to the task
    /// after the last-reader grace.
    producer_live: bool,
    /// The producer-sharing identity (R3c). `None` for entries registered by
    /// tests only; every session started through `start_session` has one, so
    /// a second start on the same key attaches instead of spawning.
    share_key: Option<SessionShareKey>,
    /// The active rendition tiers, replayed to a client that attaches to an
    /// existing producer.
    tiers: Vec<RenditionTier>,
    /// The readers currently attached to this producer (R3a/R3c).
    readers: lifecycle::ReaderTable,
    /// The user who started the session — only they (or an admin) may end it.
    user_id: String,
    /// The library the session's item belongs to — re-checked against the
    /// user's grants on every serve, so a revoked grant cuts the session off
    /// immediately instead of after the transcode finishes.
    library_id: LibraryId,
    /// The party this session serves, when party-owned. Party
    /// presence supersedes the idle watchdog for the session's WHOLE life
    /// (live and completed — the room stays alive through the completed tail
    /// and teardown ends the session explicitly) and the serving gate accepts
    /// any current participant instead of a single owner.
    party_id: Option<PartyId>,
    /// The share token this session serves, when guest-owned. The serving
    /// gate binds segment/playlist requests to the token; the token itself is
    /// re-validated (unknown/expired/revoked/scope) at the API layer on every
    /// request, so revocation cuts playback off immediately. Mutually
    /// exclusive with `party_id`.
    guest_token: Option<String>,
    /// When the session was registered — the diagnostics view's "started"
    /// stamp. Nothing in the lifecycle reads it.
    started_at: std::time::Instant,
    /// How many `.ts` segments this session has served since it was minted
    /// (the admin diagnostics view's "segments served"). Incremented on the
    /// hot serving path, so it is a plain in-memory counter, never a write.
    segments_served: u64,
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
    /// When the library grant was last re-checked per REQUESTING USER
    /// (sonic M6 — the serving route throttles the per-request DB roundtrip to
    /// this window). Keyed by user id because the re-check is per-user: a solo
    /// session has one key (its owner); a party-owned session has one key per
    /// participant, so one member's fresh check can never mask another's
    /// revoked grant for the rest of the window. Empty = stale — the FIRST
    /// request always performs a real check (a session must not serve on a
    /// cached grant it never verified).
    last_grant_check: HashMap<String, std::time::Instant>,
}

impl SessionEntry {
    /// Whether `user_id` is attached to this producer (R3c): the serving gate
    /// admits a shared session's readers, not just its technical owner.
    fn has_reader(&self, user_id: &str) -> bool {
        self.readers.has_user(user_id)
    }
}

/// Per-session start options (: a cohesive parameter object instead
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
    /// Marks the session party-owned: `PartyService` mints with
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
    /// `cleanup_expired`. `std::sync::Mutex`: lookup/insert only, never held
    /// across an await.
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
    /// `active_sessions`/`is_item_active` count only live (non-completed)
    /// entries. `std::sync::Mutex`: every critical section is synchronous
    /// (lookup/insert/mutate, extract-then-await), so no guard crosses an
    /// `.await`.
    sessions: Arc<Mutex<HashMap<String, SessionEntry>>>,
    /// Per-share-key creation locks (R3c): two clients starting the same
    /// `(item, source, anchor, ladder, audio, codec)` serialise on their key,
    /// so exactly one of them spawns the producer and the other attaches.
    /// The outer map is a `std::sync::Mutex` (lookup/insert only, never
    /// across an await); each inner lock is a `tokio::sync::Mutex` and IS
    /// held across the whole spawn-or-attach path, including its awaits.
    creation_locks: Arc<Mutex<HashMap<SessionShareKey, Arc<AsyncMutex<()>>>>>,
    /// Per-session segment-reader permits (R3b): bounds how many segment
    /// bodies a single session may stream at once.
    segment_readers: Arc<Mutex<HashMap<String, Arc<Semaphore>>>>,
    /// How long a session with zero readers survives before the producer is
    /// cancelled (R3a).
    last_reader_grace: Duration,
    /// How often the session task re-stats the source (R3d).
    source_check_interval: Duration,
    /// How long a segment body may go without the client draining bytes
    /// before the body is aborted (R3b).
    segment_stall_timeout: Duration,
    /// Party rooms. `None` (default, tests/embedded) keeps today's
    /// single-owner semantics byte-for-byte; the binary wires the shared
    /// registry so party-owned sessions can resolve participant membership at
    /// serve time without a core-service cycle.
    party_registry: Option<PartyRegistry>,
    /// Source audio codecs whose bitstream the ladder copies instead of
    /// re-encoding to AAC. Config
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
    /// Root shutdown signal + task registry (R1). When wired, every session
    /// task observes the shutdown, stops its ffmpeg producer with a bounded
    /// `SIGTERM`→`SIGKILL`, and is awaited by the binary. `None` for embedded
    /// callers and tests that never receive a shutdown signal.
    shutdown: Option<crate::shutdown::ShutdownCoordinator>,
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
            creation_locks: Arc::new(Mutex::new(HashMap::new())),
            segment_readers: Arc::new(Mutex::new(HashMap::new())),
            last_reader_grace: Duration::from_secs(DEFAULT_LAST_READER_GRACE_SECONDS),
            source_check_interval: SOURCE_CHECK_INTERVAL,
            segment_stall_timeout: DEFAULT_SEGMENT_STALL_TIMEOUT,
            party_registry: None,
            audio_passthrough_codecs: default_hls_audio_passthrough_codecs(),
            av1_gpu_ladder: true,
            shutdown: None,
        }
    }

    /// Attach the root shutdown coordinator (R1). Session tasks then observe
    /// the shutdown, stop their producers within a bounded grace, and are
    /// awaited before the write actor stops.
    pub fn with_shutdown(mut self, coordinator: crate::shutdown::ShutdownCoordinator) -> Self {
        self.shutdown = Some(coordinator);
        self
    }

    /// Set whether AV1 sources may use the full-GPU ladder (Issue 19
    /// follow-up). The binary passes the boot per-codec decode probe's verdict
    /// (`hardware::probe_codec_decode.., "av1")`); the constructor defaults
    /// to true (static-allowlist behavior) for non-wired callers.
    pub fn with_av1_gpu_ladder(mut self, on: bool) -> Self {
        self.av1_gpu_ladder = on;
        self
    }

    /// Set the source audio codecs whose bitstream the ladder copies instead
    /// of re-encoding to AAC. Config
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

    /// Override the R3 lifecycle bounds: how long a zero-reader session
    /// survives before its producer is cancelled, and how often the source is
    /// re-fingerprinted. Defaults are `3 s` / `5 s`; tests shorten them.
    pub fn with_lifecycle_guards(
        mut self,
        last_reader_grace: Duration,
        source_check_interval: Duration,
    ) -> Self {
        self.last_reader_grace = last_reader_grace;
        self.source_check_interval = source_check_interval;
        self
    }

    /// How long a segment body may go without the client draining bytes
    /// before the response is aborted (R3b).
    pub fn segment_stall_timeout(&self) -> Duration {
        self.segment_stall_timeout
    }

    /// Override the stalled-reader timeout (tests use a short value).
    pub fn with_segment_stall_timeout(mut self, timeout: Duration) -> Self {
        self.segment_stall_timeout = timeout;
        self
    }

    /// Attach the shared party registry: party-owned sessions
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
        self.encoder = mariner_media::hardware::h264_encoder(&HardwareAccelSelection {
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
        let semaphore = self.per_user_semaphore(permit_key);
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
    ///
    /// Synchronous: the std map lock covers only the lookup/insert.
    fn per_user_semaphore(&self, permit_key: &str) -> Arc<Semaphore> {
        let mut map = lock_unpoisoned(&self.per_user);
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
    ///
    /// Kept `async` only because the `PartySessionOps` trait is async
    /// (`BoxFuture`); the body takes the sync map lock and returns without an
    /// await.
    pub async fn prune_party_permit(&self, party_id: &PartyId) {
        let mut map = lock_unpoisoned(&self.per_user);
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
        // Refuse new work once the root shutdown has begun: the producer would
        // be spawned only for the same shutdown to tear it down, and the task
        // registry rejects it after this point.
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
        // — or bitstream passthrough when the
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

        // R3c: identify the producer a start would share. The key folds the
        // source revision (mtime + size), the anchor, the ladder shape and
        // the audio/codec handling, plus the sharing scope (solo/guest/party)
        // so a producer is never shared across trust boundaries.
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
        let share_key = SessionShareKey::new(
            scope,
            item_id.clone(),
            source,
            options.start_seconds,
            &tiers,
            audio_mode,
            encoder.codec,
        );
        let owner_key = owner.owner_key();
        let reader = reader_key(&owner_key, options.client_id.as_deref());

        // Serialise creation for this share key: two clients arriving
        // together must not race into two producers. The first spawns; the
        // second finds the registered entry and attaches (R3c).
        let creation_lock = self.creation_lock(&share_key);
        // Held across the spawn-or-attach path (async lock: see
        // `creation_lock`). The guard never coexists with a std registry
        // guard.
        let _creation_guard = creation_lock.lock().await;

        // A new session replaces the same client's previous producer (quick
        // back/forward navigation re-opens the same tab): detach this reader
        // from every OTHER share key before attaching, so the old producer's
        // refcount drops (and only its last reader's departure schedules its
        // cancellation — R3a). Other tabs/devices are untouched.
        self.detach_client_from_previous_sessions(&reader, &share_key)
            .await;

        // Refcount attach: a live producer with the same key already exists —
        // join it and replay from its current playlist instead of spawning a
        // second ffmpeg (R3c).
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

        // Per-user cap first (the stricter limit): the same-client session
        // was just cancelled, so its permit frees within the wait window — the
        // quick-reopen path behaves exactly like the global slot wait.
        // Party sessions key the permit on the party (not the starter), so a
        // room's stream never consumes a member's personal cap (plan §6.5);
        // guest sessions key on the share token so one link shares one cap.
        let permit_key = options
            .per_user_permit_key
            .clone()
            .unwrap_or_else(|| owner.owner_key());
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
        // GPU-ladder graph the driver refuses). Give each stage a bounded
        // startup wait and retry down the chain — GPU ladder (`scale_vaapi`) →
        // CPU chain (same encoder, auto-download decode) → software — in a
        // fresh session dir so the client's session stays valid. Pure-software
        // sessions have an empty chain, so they take the same startup wait but
        // have nothing to fall back to.
        //
        // The startup wait is a FAILURE-detection window, not a wait to be
        // served: the moment the stage's master playlist lands it is proven
        // healthy (ffmpeg writes it only after the first segment is encoded),
        // so a healthy session returns in ~first-segment time instead of
        // sleeping out the whole window. Only an actual exit is evaluated
        // against the fallback chain below; a session that signals neither
        // (slow first segment/hang) waits the bound and hands off to the
        // client's manifest poll.
        //
        // Not every fast exit is a failure: a session re-anchored near the
        // content's end (skip-credits-to-EOF, scrub to the last seconds)
        // legitimately encodes its short tail and exits 0 within the startup
        // wait. Falling back on that would kill a perfectly good session and
        // churn the whole chain — each attempt re-encoding the tail — the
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

            // Wait for the stage to prove itself: an exit means a startup
            // failure (or a completed tail), a written master playlist means
            // the encoder produced real output. The master returns the wait
            // immediately, so a healthy session starts in ~first-segment time
            // — the bound only matters when neither signal arrives. One wait
            // covers both the fallback verdict and the manifest readiness the
            // client needs.
            let mut startup =
                hls::wait_for_startup(&mut handle, &session_dir.join("master.m3u8"), STARTUP_WAIT)
                    .await
                    .map_err(|e| HlsServiceError::Hls(hls::HlsError::IoError(e.to_string())))?;

            for next in hls::session_fallbacks(&active_encoder, codec, sw_video_enc) {
                if startup != hls::StartupState::Exited {
                    break; // the current stage is healthy (or still starting) — done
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
                            "HLS transcode completed within the startup wait (tail-anchored session); keeping it"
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
                // Give the fallback stage the same bounded chance to prove
                // itself (master) or fail (exit) before the caller returns.
                startup = hls::wait_for_startup(
                    &mut handle,
                    &session_dir.join("master.m3u8"),
                    STARTUP_WAIT,
                )
                .await
                .map_err(|e| HlsServiceError::Hls(hls::HlsError::IoError(e.to_string())))?;
            }

            // A slow first segment (neither signal within the startup wait) is
            // not a failure: the session is returned and the client's manifest
            // poll covers the remaining encode time. Only a process that is
            // still running can still write the master — an exited one (dead
            // anchor, completed tail, exhausted ladder) is handled below.
            if startup == hls::StartupState::Running {
                tracing::debug!(
                    session_id = %session_id,
                    "master.m3u8 not written within the startup wait — the client's manifest retry covers it"
                );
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
        // serving route can re-check the grant on every request.
        let (cancel_tx, cancel_rx) = watch::channel(false);
        let transcode_pid = handle.pid();
        {
            let mut entry = SessionEntry {
                item_id: item_id.clone(),
                completed: false,
                producer_live: true,
                share_key: Some(share_key),
                tiers: tiers.clone(),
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
                last_segment_request: std::time::Instant::now(),
                last_grant_check: HashMap::new(),
            };
            // The starting client is this producer's first reader; every
            // attach after this increments the refcount (R3c).
            debug_assert_eq!(
                entry
                    .readers
                    .attach(reader, owner_key.clone(), lifecycle::now()),
                lifecycle::AttachOutcome::Attached,
                "a fresh producer's reader table cannot be full"
            );
            let mut sessions = lock_unpoisoned(&self.sessions);
            sessions.insert(bg_session_id.clone(), entry);
        }
        let sessions_registry = self.sessions.clone();
        // The source path is read by the transcode; the cleanup task drops its
        // pages at session end (the spawn closure below is `move`).
        let bg_file_path = file_path.to_path_buf();
        let teardown_grace = self.teardown_grace;
        let pause_grace = self.pause_grace;
        let last_reader_grace = self.last_reader_grace;
        let source_check_interval = self.source_check_interval;
        let bg_source = source;
        // M5: the task re-acquires the slot when a suspended session resumes
        // — capture the semaphores here (the per-user one is the same Arc
        // `acquire_per_user` resolved, so the cap is shared).
        let global_sem = self.semaphore.clone();
        let per_user_sem = self.per_user_semaphore(&permit_key);
        //  the resume arm consults the party registry so a party-
        // owned session only wakes its transcode while the room is playing.
        let party_registry = self.party_registry.clone();
        let segment_readers = self.segment_readers.clone();
        // R1: the root shutdown token. The session task selects on it, stops
        // the producer with a bounded SIGTERM→SIGKILL, and is registered with
        // the coordinator so the binary awaits it before the write actor
        // stops.
        let shutdown = self.shutdown.clone();
        let shutdown_token = shutdown.as_ref().map(|coordinator| coordinator.token());
        let stop_policy = mariner_media::process::DEFAULT_STOP_POLICY;

        let session_task = async move {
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
            // R3a: reap a session whose last reader left and never came
            // back. R3d: fail the session when its source changes/vanishes.
            let mut reader_check = tokio::time::interval(READER_CHECK_INTERVAL);
            reader_check.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            let mut source_check = tokio::time::interval(source_check_interval);
            source_check.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            // Fix D: the task outlives the transcode. `transcode_outcome`
            // records the exit the first time `wait` returns, then the loop
            // keeps ticking the idle check so a COMPLETED session's dir is
            // reaped after `teardown_grace` instead of lingering until the
            // TTL cleanup. The loop only exits via a watchdog abort
            // (idle/cancelled/last-reader/source-lost).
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
                            lock_unpoisoned(&sessions_registry).get_mut(&bg_session_id)
                        {
                            entry.completed = true;
                            entry.producer_live = false;
                            entry.transcode_pid = None;
                        }
                        // The transcode is done — nothing will ever encode for
                        // this session again (a seek beyond its window starts a
                        // NEW session), so release the slot now instead of
                        // pinning it until the idle reap. Solo clients DELETE
                        // the session at end-of-play anyway; party sessions
                        // never DELETE, so this drop is what frees the slot the
                        // moment a party's item completes — its dir keeps
                        // serving the buffered tail from disk.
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
                        //  Under 1S the room stays alive through the
                        // completed tail (members keep control + serving from
                        // disk), so only a room that no longer exists may be
                        // reaped — teardown normally ends the session in the
                        // same step as the room, so this arm is the backstop
                        // for rooms gone without an explicit end.
                        let party_id = {
                            let sessions = lock_unpoisoned(&sessions_registry);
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
                        continue;
                    }
                    _ = reader_check.tick() => {
                        // R3a: the last reader explicitly left (DELETE or a
                        // same-client re-attach elsewhere) and nothing came
                        // back within the grace. Party sessions are owned by
                        // presence, not refcount — their idle/presence arm
                        // already handles an empty room, so never cancel a
                        // party producer here.
                        if last_reader_should_reap(
                            &sessions_registry,
                            &bg_session_id,
                            last_reader_grace,
                        )
                        .await
                        {
                            break Abort::LastReader;
                        }
                        continue;
                    }
                    _ = source_check.tick() => {
                        // R3d: a replaced/resized/removed source must fail the
                        // session instead of serving bytes from a file the
                        // transcode no longer matches.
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
                                    // The sender was dropped without a value
                                    // (the registry entry vanished) — the
                                    // channel can never yield again, so
                                    // disarm the arm: an always-Ready select
                                    // branch would busy-spin this loop, and
                                    // `borrow` on a closed channel panics.
                                    cancel_rx = None;
                                    None
                                }
                            },
                            None => std::future::pending().await,
                        }
                    } => changed,
                    // R1: the process is shutting down. Stop accepting (the
                    // listener is already closed) and tear the producer down
                    // with the bounded stop policy below.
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
                Abort::Shutdown => {
                    tracing::info!(
                        session_id = %bg_session_id,
                        "shutdown: stopping the HLS producer"
                    );
                }
            }
            // Drop the per-session segment-reader semaphore so the map does
            // not accumulate one entry per session ever served (R3b).
            lock_unpoisoned(&segment_readers).remove(&bg_session_id);
            // R1: stop the child explicitly (SIGTERM, then a bounded SIGKILL)
            // instead of dropping the handle and hoping `kill_on_drop` reaps
            // it. The outcome makes an unkillable (D-state) child visible.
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
                // Fix B: evict the segment files' pages BEFORE unlink so the
                // container's counted memory drops immediately (the pages were
                // reclaimable but nothing was dropping them).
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
                // The transcode read the whole source (or a long prefix); evict
                // its pages from the cgroup's file cache so an evening of
                // playback doesn't leave multi-GB of reclaimable-but-counted
                // memory behind (same rationale as the probe/trickplay drops).
                mariner_media::util::drop_file_page_cache(&bg_file_path);
            }
            // Shutdown skips the cache-dir walk/unlink: it can block on a hung
            // mount and the TTL cleanup (or the next boot) reclaims it. The
            // producer is dead, so the dir is inert.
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
            },
            effective_start,
        ))
    }

    /// Orchestrate a full playback-session start (: the use case lives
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
        // re-check the grant on every segment/playlist request (a
        // revoked grant must cut an ongoing session off, not just block new
        // ones). The item was just resolved above, so a failure here is a DB
        // race, not a missing row.
        let library_id = media_item::find_by_id(&stream.pool(), item_id.clone())
            .await
            .map_err(|e| HlsServiceError::Database(e.to_string()))?
            .library_id;

        let file_path = Path::new(&meta.file_path);

        // Clamp the start to the probed duration when known, and to a sane
        // absolute bound otherwise (see [`resolve_requested_start`]).
        let start_seconds =
            resolve_requested_start(file_path, meta.duration_seconds, options.start_seconds).await;

        // Start the transcode first: only a session that actually holds the
        // transcode slot publishes a stream-started event / creates a playback
        // session row — a Busy failure must not leave either behind.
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

    /// Start a guest HLS session for a share-token holder. Mirrors
    /// [`Self::start_playback_session`] but the guest has no account: no
    /// library-grant viewer check, no parental restriction (the token's scope
    /// is the access control — the API validated it), no playback row, and no
    /// `StreamStarted` event. The session is bound to `token` so the serving
    /// gate can verify the requester.
    pub async fn start_guest_session(
        &self,
        stream: &StreamService,
        item_id: ItemId,
        token: String,
        options: HlsSessionOptions,
    ) -> Result<StartedHlsSession, HlsServiceError> {
        // Resolve item metadata with no viewer/restriction: validates the item
        // exists and the file is present without applying per-user grants.
        let meta: StreamMetadata = stream.resolve_metadata(item_id.clone(), None, None).await?;

        let library_id = media_item::find_by_id(&stream.pool(), item_id.clone())
            .await
            .map_err(|e| HlsServiceError::Database(e.to_string()))?
            .library_id;

        let file_path = Path::new(&meta.file_path);
        let start_seconds =
            resolve_requested_start(file_path, meta.duration_seconds, options.start_seconds).await;

        // No playback row, no `StreamStarted` — guest access never creates
        // per-user playback state (design decision).
        let (info, actual_start_seconds) = self
            .start_session(
                &stream.pool(),
                item_id,
                file_path,
                None,
                HlsSessionOwner::Guest { token, library_id },
                HlsSessionOptions {
                    start_seconds,
                    client_id: options.client_id,
                    party_id: None,
                    // Guest sessions key on the token, not a per-user cap.
                    per_user_permit_key: options.per_user_permit_key,
                },
            )
            .await?;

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

    /// The per-share-key creation lock (R3c): starts with the same key
    /// serialise here so exactly one spawns the producer and the rest attach.
    /// Idle entries (only the map holds the `Arc`) are pruned opportunistically.
    ///
    /// The outer map is synchronous (prune + lookup/insert, no await); the
    /// returned inner lock is a `tokio::sync::Mutex` because it is held across
    /// the whole spawn-or-attach path — [`Self::start_session`] awaits source
    /// reads, permit acquisition and the producer spawn under it, so it cannot
    /// be a `std::sync::Mutex` (a guard must never cross an `.await`).
    fn creation_lock(&self, key: &SessionShareKey) -> Arc<AsyncMutex<()>> {
        let mut locks = lock_unpoisoned(&self.creation_locks);
        locks.retain(|_, lock| Arc::strong_count(lock) > 1);
        locks
            .entry(key.clone())
            .or_insert_with(|| Arc::new(AsyncMutex::new(())))
            .clone()
    }

    /// Attach `reader` to a live producer with the same share key (R3c).
    /// Returns its [`HlsSessionInfo`] so the new client replays from the
    /// current playlist; `None` means no live producer exists and the caller
    /// must spawn one.
    async fn try_attach_session(
        &self,
        key: &SessionShareKey,
        reader: &str,
        reader_user: &str,
    ) -> Result<Option<HlsSessionInfo>, HlsServiceError> {
        let mut sessions = lock_unpoisoned(&self.sessions);
        for (session_id, entry) in sessions.iter_mut() {
            // Only a live producer is attachable: a completed dir is a
            // replay-only tail and is already on its teardown path.
            if entry.completed || entry.share_key.as_ref() != Some(key) {
                continue;
            }
            if entry.readers.attach(
                reader.to_string(),
                reader_user.to_string(),
                lifecycle::now(),
            ) == lifecycle::AttachOutcome::Refused
            {
                return Err(HlsServiceError::ReaderLimitReached);
            }
            return Ok(Some(HlsSessionInfo {
                session_id: session_id.clone(),
                session_dir: self.cache_dir.join(session_id),
                master_playlist_path: self.cache_dir.join(session_id).join("master.m3u8"),
                tiers: entry.tiers.clone(),
            }));
        }
        Ok(None)
    }

    /// Detach `reader` from every session that is NOT the producer this start
    /// is attaching to — the one-live-producer-per-client policy (R3a/R3c).
    /// Only the LAST reader's departure schedules a cancellation; a producer
    /// another tab/device still reads is left running. Party-owned sessions
    /// are skipped: their lifecycle is presence-owned, never refcount-owned.
    async fn detach_client_from_previous_sessions(&self, reader: &str, keep: &SessionShareKey) {
        let now = lifecycle::now();
        let mut finished = Vec::new();
        {
            let mut sessions = lock_unpoisoned(&self.sessions);
            for (session_id, entry) in sessions.iter_mut() {
                if entry.party_id.is_some() {
                    continue;
                }
                if !entry.completed && entry.share_key.as_ref() == Some(keep) {
                    continue;
                }
                if !entry.readers.detach(reader, now) {
                    continue;
                }
                // A completed/lingering entry has no task to reap it; a live
                // producer is left to its session task's last-reader arm.
                if entry.readers.is_empty() && !entry.producer_live {
                    let _ = entry.cancel.send(true);
                    finished.push(session_id.clone());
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

    /// The number of readers currently attached to `session_id` (diagnostics
    /// and tests; 0 for an unknown session).
    pub async fn session_reader_count(&self, session_id: &str) -> usize {
        let sessions = lock_unpoisoned(&self.sessions);
        sessions
            .get(session_id)
            .map(|entry| entry.readers.len())
            .unwrap_or(0)
    }

    /// Read-only snapshots of every registered HLS session (live and
    /// completed) — the admin active-session diagnostics view's HLS input.
    ///
    /// Cheap and side-effect free: one registry lock pass copies the facts,
    /// then the segment-reader permit map is read for the in-flight count.
    /// Nothing here allocates per request on the serving path, and no token,
    /// path, or handle escapes the service. The caller decides which
    /// snapshots are "active" (the diagnostics view drops completed ones).
    pub async fn session_snapshots(&self) -> Vec<HlsSessionSnapshot> {
        /// The registry facts copied under the sessions lock; the segment
        /// permit counts are added after the lock is released.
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
                    // A suspended producer has released its permits (M5), so
                    // liveness AND an unpaused watchdog state mean the slot is
                    // actually held.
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

        // Read the per-session segment-reader semaphores in one pass; the map
        // lock is held only for the counts, never across the sessions lock.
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

    /// Test-only seam: register a session entry directly so the admin
    /// diagnostics tests can exercise the view without ffmpeg. Never present
    /// in a production build.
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
                )
            }),
            tiers: Vec::new(),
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
            last_segment_request: std::time::Instant::now(),
            last_grant_check: HashMap::new(),
        };
        lock_unpoisoned(&self.sessions).insert(seed.session_id, entry);
    }

    /// Try to take one of `session_id`'s segment-reader permits (R3b).
    /// `None` means the session already has [`MAX_SEGMENT_READERS_PER_SESSION`]
    /// segment bodies in flight — the route answers 429 instead of opening
    /// another unbounded file stream.
    pub async fn try_acquire_segment_reader(
        &self,
        session_id: &str,
    ) -> Option<OwnedSemaphorePermit> {
        let semaphore = {
            let mut readers = lock_unpoisoned(&self.segment_readers);
            readers
                .entry(session_id.to_string())
                .or_insert_with(|| Arc::new(Semaphore::new(MAX_SEGMENT_READERS_PER_SESSION)))
                .clone()
        };
        semaphore.try_acquire_owned().ok()
    }

    /// Whether `user_id` may END `session_id` through the external endpoint
    /// (gauntlet M2): an admin always may; a party-owned session belongs to
    /// the room's CURRENT members, so a member who left (or lost their
    /// grant) keeps no kill switch — the same membership rule the serving
    /// gate applies. Solo sessions return `true` here and keep the stricter
    /// owner/reader rule inside [`Self::end_session`]. The room's own flows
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

    /// End a live HLS session: stop its transcode, remove its session dir,
    /// and release the single transcode slot immediately. Only the session's
    /// owner (or an admin) can end it; an unknown or foreign session reports
    /// [`HlsServiceError::SessionNotFound`] so the endpoint never confirms
    /// whether a session exists.
    ///
    /// Shared sessions are refcounted (R3a/R3c): ending detaches THIS user's
    /// readers, and the producer is cancelled only when the last reader is
    /// gone — never out from under another viewer.
    pub async fn end_session(
        &self,
        session_id: &str,
        user_id: &UserId,
        is_admin: bool,
    ) -> Result<(), HlsServiceError> {
        self.end_session_with_client(session_id, user_id, is_admin, None)
            .await
    }

    /// [`Self::end_session`] with the caller's per-tab client identity: only
    /// that tab's reader is detached, so closing one tab never cancels a
    /// producer another tab of the same user still reads.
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

    /// End a guest-owned session: only the token that owns it may end it.
    /// Unknown or foreign sessions report [`HlsServiceError::SessionNotFound`]
    /// (never confirms existence). The token itself is validated at the API
    /// layer before this is called.
    pub async fn end_guest_session(
        &self,
        session_id: &str,
        token: &str,
    ) -> Result<(), HlsServiceError> {
        self.end_guest_session_with_client(session_id, token, None)
            .await
    }

    /// [`Self::end_guest_session`] with the guest tab's client identity, so
    /// closing one tab of a share link detaches only that reader.
    pub async fn end_guest_session_with_client(
        &self,
        session_id: &str,
        token: &str,
        client_id: Option<&str>,
    ) -> Result<(), HlsServiceError> {
        self.detach_reader(session_id, &guest_permit_key(token), None, false, client_id)
            .await
    }

    /// Detach a caller's reader(s) from a session (R3a/R3c), authorizing the
    /// caller as owner, admin, attached reader, or current party participant.
    /// The producer is cancelled when the last reader leaves (after the
    /// last-reader grace for a live solo/guest producer, immediately for a
    /// completed or party session).
    async fn detach_reader(
        &self,
        session_id: &str,
        user_key: &str,
        user_id: Option<&UserId>,
        is_admin: bool,
        client_id: Option<&str>,
    ) -> Result<(), HlsServiceError> {
        // Phase 1: decide whether the caller may touch the session at all.
        // The party-membership lookup is async (in-memory registry lock), so
        // it runs outside the sessions lock.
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
                    // A party participant may end the room's session; the
                    // registry is consulted below.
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

        // Phase 2: mutate the entry under one lock (lookup + detach + remove
        // cannot race a vanish).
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
                }
                None => {
                    entry.readers.detach_user(user_key, now);
                }
            }
            // Party end is the room's explicit kill switch: the API gated it
            // on CURRENT membership, and presence (not refcount) owns the
            // room — end it now regardless of attached readers. An ADMIN
            // ending SOMEONE ELSE's session is the operator kill switch and
            // likewise ends the producer immediately; an admin ending their
            // OWN session is just a viewer detaching (refcount + grace).
            let operator_kill = is_admin && entry.user_id != user_key;
            if operator_kill || is_party {
                remove_now = true;
            } else if entry.readers.is_empty() {
                if entry.producer_live {
                    // Schedule the short grace (a legacy caller ending a
                    // session it never attached to starts the clock here); a
                    // re-attach clears it. The session task's reader arm
                    // performs the teardown.
                    entry.readers.mark_empty(now);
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

    /// Remove a session dir and evict its page cache. Safe when the dir is
    /// already gone (the session task's own teardown won the race).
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
    }

    /// Whether a guest token may serve files from the session: the session
    /// must be guest-owned by exactly this token. The token's own validity
    /// (unknown/expired/revoked/scope) is checked at the API layer before this
    /// binding check, so removing a token cuts playback off on the next
    /// request. Also gates the dir touch, so a foreign request cannot keep a
    /// session's idle watchdog from firing.
    pub async fn guest_session_owner(&self, session_id: &str, token: &str) -> bool {
        let sessions = lock_unpoisoned(&self.sessions);
        sessions
            .get(session_id)
            .is_some_and(|entry| entry.guest_token.as_deref() == Some(token))
    }

    /// Whether `user_id` may serve files from the session: the session's
    /// owner or an admin — or, for party-owned sessions, any current party
    /// participant — AND the library grant is still in force for the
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
            let mut sessions = lock_unpoisoned(&self.sessions);
            let Some(entry) = sessions.get_mut(session_id) else {
                return false;
            };
            // Solo/guest sessions serve their technical owner, plus every
            // reader that explicitly attached to this shared producer (R3c) —
            // starting playback is what validates the item under the reader's
            // own content restriction, so an attached reader is authorized
            // content-wise. A leaked session UUID alone grants nothing.
            if entry.party_id.is_none()
                && entry.user_id != user_id.as_str()
                && !entry.has_reader(user_id.as_str())
            {
                return false;
            }
            (entry.party_id.clone(), entry.library_id.clone())
        };
        // Party-owned sessions: the requester must be a current participant.
        // The registry lookup is a plain in-memory read — no DB. Membership is
        // resolvable for the whole life of a party-owned session: the room is
        // removed only by teardown, which ends the session in the same step
        //
        if let Some(party_id) = party_id {
            let Some(registry) = &self.party_registry else {
                // Party-owned session without a registry (broken wiring): deny.
                return false;
            };
            if !registry.contains_participant(&party_id, user_id).await {
                return false;
            }
        }
        //  the grant can be revoked mid-session (admin UI) — a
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
        // Cache the freshness ONLY on an allowed verdict: a denied re-check
        // (revoked grant) must not be hidden for the rest of the window — the
        // stale timestamp makes every subsequent request re-check, so the
        // session is cut off instead of being served once per window.
        if allowed && let Some(entry) = lock_unpoisoned(&self.sessions).get_mut(session_id) {
            entry
                .last_grant_check
                .insert(user_id.to_string(), std::time::Instant::now());
        }
        allowed
    }

    /// The session's completion state, for the party sweep:
    /// `Some(true)` = the transcode finished (end of item), `Some(false)` =
    /// still running, `None` = no such session (crashed/ended/never existed).
    pub async fn session_completed(&self, session_id: &str) -> Option<bool> {
        let sessions = lock_unpoisoned(&self.sessions);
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
        let mut sessions = lock_unpoisoned(&self.sessions);
        let Some(entry) = sessions.get_mut(session_id) else {
            return;
        };
        entry.last_segment_request = std::time::Instant::now();
        // The admin diagnostics view's "segments served" — a plain in-memory
        // counter on the lock this call already holds, never a write.
        entry.segments_served = entry.segments_served.saturating_add(1);
    }

    /// Drop every ephemeral in-memory HLS session entry, creation lock and
    /// segment-reader permit entry (R2 startup reconciliation).
    ///
    /// A process restart cannot inherit a live session: the old registry died
    /// with the old process, so anything still on disk is stale and anything
    /// still in this map was registered by test/embedded code before the boot
    /// sequence ran. Clearing here is the explicit "no stale entry survives"
    /// step; the binary calls it before serving, never while sessions run.
    /// Returns the number of session entries dropped.
    pub async fn reset_ephemeral_registry(&self) -> usize {
        let dropped = {
            let mut sessions = lock_unpoisoned(&self.sessions);
            let dropped = sessions.len();
            sessions.clear();
            dropped
        };
        lock_unpoisoned(&self.creation_locks).clear();
        lock_unpoisoned(&self.segment_readers).clear();
        dropped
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
        // Drop the dead sessions' segment-reader semaphores (R3b) — the map
        // is bounded by live sessions, never by sessions that ever served.
        if !dead.is_empty() {
            let mut readers = lock_unpoisoned(&self.segment_readers);
            for id in &dead {
                readers.remove(id.as_str());
            }
        }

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

/// The per-user transcode-permit key a party's sessions hold: the
/// room's own key, so a shared session never consumes the starter's per-user
/// cap. `MintSpec::client_key` (the same-client replacement id) uses the same
/// value — a party session has one HLS identity, used for both.
pub(crate) fn party_permit_key(party_id: &PartyId) -> String {
    format!("party:{party_id}")
}

/// The per-token transcode-permit key a guest session holds: the share link's
/// own key, so a guest stream never consumes a real user's per-user cap and a
/// single shared link is bounded by `max_sessions_per_user`. Used for the
/// permit map and as the session's owner identity.
fn guest_permit_key(token: &str) -> String {
    format!("guest:{token}")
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

/// Whether a suspended party-owned transcode may resume: only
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
        let sessions = lock_unpoisoned(sessions);
        sessions.get(session_id).and_then(|e| e.party_id.clone())
    };
    let party_id = party_id?;
    registry.transport_playing(&party_id).await
}

/// Whether a session's last-reader grace has elapsed (R3a): no reader is
/// attached and the last-reader grace clock has run out. The session task
/// ticks this so an explicitly detached last reader ends the producer
/// promptly instead of waiting out the 180 s idle watchdog.
///
/// When it returns `true` the entry is removed under the same lock: a client
/// attaching at that instant must not be handed a producer that is already on
/// its teardown path.
async fn last_reader_should_reap(
    sessions: &Arc<Mutex<HashMap<String, SessionEntry>>>,
    session_id: &str,
    grace: Duration,
) -> bool {
    let mut sessions = lock_unpoisoned(sessions);
    let lapsed = sessions.get(session_id).is_some_and(|entry| {
        // Party sessions are presence-owned: never refcount-cancel them.
        entry.party_id.is_none() && entry.readers.last_reader_lapsed(lifecycle::now(), grace)
    });
    if lapsed {
        sessions.remove(session_id);
    }
    lapsed
}

/// Whether a suspended session's client is requesting segments again — the
/// task's gate for re-acquiring the slot and SIGCONT (M5).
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
    let mut sessions = lock_unpoisoned(sessions);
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
    // pid-reuse window is closed: the zombie holds the pid until `wait`
    // reaps it and the completion path clears `transcode_pid` immediately
    // after, under the same lock (L13). Justification: WI-2 pause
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
        // A panic under the guard poisons the std mutex. The registry maps
        // hold plain data, so the helper must recover the guard and keep the
        // service usable instead of propagating the poison (no unwrap/panic
        // outside tests).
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
        // Exercises the std registry locks under real contention: writers
        // insert + look up sessions and acquire per-user permits while the
        // diagnostics reader snapshots the whole registry and the cleanup task
        // purges dirless entries. If a guard were held across an await or the
        // lock order inverted, this join would hang; the outer timeout turns
        // that into a failure instead of a stuck suite.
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
                    // Give the entry a live dir so the concurrent cleanup pass
                    // keeps it — the lookup assertions below must see the
                    // entry the writer just inserted.
                    std::fs::create_dir_all(service.cache_dir().join(&id)).expect("session dir");
                    let _rx = register_test_session(&service, &id, "owner", &library, None).await;
                    assert_eq!(
                        service.session_reader_count(&id).await,
                        1,
                        "the inserted session keeps its reader"
                    );
                    assert_eq!(service.session_completed(&id).await, Some(false));
                    // The per-user permit map is a different lock in the same
                    // family — contend it from every writer too.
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
                    // One pass over the sessions map plus the segment-reader
                    // map, concurrently with the writers above.
                    let _ = service.session_snapshots().await;
                }
            })
        };

        let cleaner = {
            let service = service.clone();
            tokio::spawn(async move {
                for _ in 0..20 {
                    // Purges entries whose session dir is gone. The writers'
                    // dirs exist, so this races only inserts that have not
                    // landed yet — exactly the interleaving under test.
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

        // A final reset still drains every map — the contended passes left the
        // registry consistent and lockable.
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
    ///  serving-gate tests.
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
                last_segment_request: std::time::Instant::now(),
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
            !lock_unpoisoned(&service.sessions).contains_key(&session_id),
            "registry entry must be gone after end_session"
        );
    }

    // ── Fix A: pause watchdog ───────────────────────────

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

        // M5: a segment request clocks the watchdog but does NOT resume — the
        // session task owns resume so the transcode slot can be re-acquired
        // first (a running transcode always holds its permits).
        service.note_segment_request(&session_id).await;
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
        )
    }

    /// Register an attachable live producer (no ffmpeg) for the refcount
    /// tests: `producer_live` makes the teardown task-owned, and the share key
    /// makes it joinable.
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
                last_segment_request: std::time::Instant::now(),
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

        // A new session from Alice's tab-1 detaches that reader from her old
        // producer (the quick back/forward case). The old entry has no live
        // producer, so its teardown is immediate; other tabs and other users
        // are untouched.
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
        // R3c: two clients on the same share key join ONE producer; the
        // producer's entry survives until the LAST reader detaches, and the
        // last-reader grace (not an immediate kill) schedules teardown.
        use std::time::Duration;
        let (_tmp, cache) = test_cache_dir();
        let service = HlsService::new(cache, 3600, 1, 1);
        let key = test_share_key();
        let alice = "550e8400-e29b-41d4-a716-446655440000";
        let bob = "550e8400-e29b-41d4-a716-446655440001";
        let _rx =
            register_shared_test_session(&service, "shared", key.clone(), alice, "tab-a").await;

        // Bob's start finds the live producer and attaches instead of
        // spawning: same session identity, reader count 2.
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
            !last_reader_should_reap(&service.sessions, "shared", Duration::ZERO).await,
            "one reader still holds it"
        );

        // Bob leaves: the refcount hits 0 and the short grace starts. The
        // entry stays until the session task's reader arm reaps it.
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
            last_reader_should_reap(&service.sessions, "shared", Duration::ZERO).await,
            "the last reader's departure starts the grace clock"
        );
        assert!(
            !lock_unpoisoned(&service.sessions).contains_key("shared"),
            "the reaped entry can no longer be attached to"
        );
    }

    #[tokio::test]
    async fn last_reader_never_reaps_a_party_session() {
        // Party lifecycle is presence-owned: even with zero attached readers,
        // the refcount arm must never cancel a room's producer (its idle arm
        // owns room-gone teardown).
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
            !last_reader_should_reap(&service.sessions, "party", Duration::ZERO).await,
            "a party producer is not refcount-cancelled"
        );
        assert!(
            lock_unpoisoned(&service.sessions).contains_key("party"),
            "the party entry survives"
        );
    }

    #[tokio::test]
    async fn a_reader_never_sees_another_session_through_attachment() {
        // The serving gate admits an attached reader of a shared session (R3c)
        // — and only an attached one: a leaked UUID stays useless.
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
        // Pin the session to the seeded library (the helper uses the static
        // test library id).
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
        //  on the serving path: a revoked grant must cut an ongoing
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
            mariner_db::models::library::LibraryType::Movie,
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
        mariner_db::models::user_library::grant(&db.handle, user.id.clone(), lib.id.clone())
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
        // the encoder for that is pure waste.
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
        //  serving gate: a party-owned session serves any current
        // participant (not just the owner), denies non-participants, and the
        // throttled re-check runs per REQUESTING participant — a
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

        // Revoke ALICE only: after the re-check window she is cut off, while
        // MOM — whose own grant still holds — keeps serving (the re-check is
        // per requesting participant, never a shared cached verdict).
        mariner_db::models::user_library::revoke(&db.handle, alice.id.clone(), lib.id.clone())
            .await
            .expect("revoke alice");
        // Force alice's OWN re-check window stale (her earlier checks cached
        // her grant under her own key).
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
        //  1S: the party ends by presence, never by encoder exit — the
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
}
