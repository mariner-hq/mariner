//! Server-authoritative watch-together parties (MAR-049).
//!
//! A party is an in-memory room: one item, a set of participant seats, and a
//! server-owned playback timeline. The server is the clock — it broadcasts
//! authoritative transport snapshots (play/pause/position) over a per-party
//! broadcast channel, and every client is a view of that state, never a peer.
//!
//! Rooms are deliberately NOT persisted (same posture as the HLS session
//! registry): a server restart drops them. The only collaborators crossing
//! module boundaries are the HLS session machinery (mint/end/completion via
//! [`PartySessionOps`]) and the item/user repositories used by the access
//! checks every join/start performs.
//!
//! The room channel is deliberately NOT the global domain-event
//! `EventBus`/SSE fan-out: that channel delivers every event to every
//! authenticated client, and party transport state must reach only current
//! participants (server-side membership, not UI filtering). HlsService reads
//! participant membership through [`PartyRegistry`] so its serving gate can
//! accept any current participant of a party-owned session without a
//! core-service cycle. Presence-only lifecycle events (`party.created` /
//! `party.ended`) DO ride the global `/api/v1/events` fan-out — discovery is
//! for non-members (the nav indicator / item-page join affordance), and the
//! payloads carry no transport state.
//!
//! Lock discipline: the per-room [`Mutex`] is never held across an await of
//! the session ops or a DB query. State-changing flows lock → validate +
//! snapshot → unlock → await → re-lock → apply/broadcast — the room mutex
//! never crosses an await.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures_util::future::BoxFuture;
use serde::Serialize;
use serde_json::{json, Value};
use sqlx::SqlitePool;
use thiserror::Error;
use tokio::sync::{broadcast, Mutex, RwLock};

use crate::domain::{ItemId, LibraryId, PartyId, UserId};
use crate::events::EventBus;
use crate::models::error::ModelError;
use crate::models::media_item::{self, MediaItem};
use crate::models::{media_metadata, tv_season, tv_show, user};
use crate::parental::ContentRestriction;
use crate::services::access;
use crate::services::error::ServiceError;
use crate::services::hls::{
    party_permit_key, HlsService, HlsServiceError, HlsSessionOptions, PlaybackRequest,
    StartedHlsSession,
};
use crate::services::parental::assert_item_viewable;
use crate::services::{PlaybackService, StreamService};

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

/// Maximum participant seats per party.
pub const PARTY_MAX_PARTICIPANTS: usize = 8;
/// Registry bound: guards creation abuse. Rooms are tiny, but unbounded
/// growth is still unbounded growth.
pub const PARTY_MAX_ROOMS: usize = 64;
/// Per-user bound on simultaneously-held seats across rooms (gauntlet M3):
/// one user must not be able to fill the registry alone by opening a room
/// per viewable item and holding each alive with an SSE connection. Rooms
/// are per-item and seats die with their disconnect grace, so a family's
/// real usage (one or two simultaneous watch-parties) never approaches this.
pub const PARTY_MAX_ACTIVE_ROOMS_PER_USER: usize = 3;
/// Per-seat bound on concurrent party-SSE connections (gauntlet M3): a
/// member's room events fan out once per open connection, so an unbounded
/// open-connection loop multiplies every broadcast for everyone in the room.
/// Legitimate multi-tab/multi-device viewing is a handful.
pub const PARTY_MAX_CONNECTIONS_PER_SEAT: u32 = 8;
/// Room broadcast buffer — larger than 30 s of 1 Hz heartbeats, so a client
/// that missed a window gets a lag error (and reconnects fresh) instead of
/// silently losing transport state.
pub const PARTY_ROOM_CHANNEL_CAPACITY: usize = 256;
/// Heartbeat cadence while a party is playing (the binary spawns the loop).
pub const PARTY_HEARTBEAT_INTERVAL: Duration = Duration::from_secs(1);
/// Sweep cadence: seat-grace expiry, empty-room teardown, session health.
pub const PARTY_SWEEP_INTERVAL: Duration = Duration::from_secs(15);
/// How long a seat with zero live party-SSE connections is kept before the
/// sweep evicts it. The grace absorbs wifi blips / laptop-lid closes
/// (EventSource auto-reconnects — the recovery signal is the SSE connection
/// itself, not a client POST).
pub const PARTY_SEAT_DISCONNECT_GRACE: Duration = Duration::from_secs(30);
/// Forward margin for the in-window seek rule: a seek beyond the live
/// position plus this lead re-mints the shared session instead of making
/// followers wait on a not-yet-encoded segment.
pub const PARTY_SEEK_LEAD_SECONDS: f64 = 5.0;
/// Minimum content a re-mint anchor must leave after it (s), mirroring the
/// web player's solo far-seek cap (`HLS_END_RUNWAY_S`). A session anchored
/// in the very last second of content produces no segments — the encoder
/// hits EOF before the first — and "completes" instantly, leaving every
/// member stuck at loading. Re-mint anchors are therefore capped at
/// `duration − PARTY_MINT_END_RUNWAY_S` so the tail always has runway and
/// plays out to `ended`.
pub const PARTY_MINT_END_RUNWAY_S: f64 = 1.0;
/// How often the sweep re-validates a CONNECTED seat's ongoing access to the
/// party item (library grant + rating, rebuilt from the member's current DB
/// row). Mirrors the HLS serving gate's per-user grant window: revocation
/// cuts a member's room powers within this interval, without a DB roundtrip
/// on every sweep tick.
pub const PARTY_ENTITLEMENT_RECHECK: Duration = Duration::from_secs(30);
/// Re-mint attempts (session crashed/ended while seats remain) before the
/// party ends with `stream_failed`.
pub const PARTY_MINT_RETRY_CEILING: u32 = 3;

/// Ring-buffer depth kept per room for chat backfill: a member who (re)joins
/// or whose SSE lagged sees the room's last messages/reactions through the
/// party detail's `recent_chat`. Bounded; dies with the room (throw-away by
/// design — chat is never persisted).
pub const PARTY_CHAT_RING_CAPACITY: usize = 50;
/// Longest chat body in Unicode scalar values — ZWJ emoji sequences count a
/// few scalars each, so a plain char cap stays generous and never splits an
/// emoji.
pub const PARTY_CHAT_MAX_LEN: usize = 500;
/// Minimum gap between one member's TEXT messages. A flood must not spam the
/// room channel or every client's render path.
pub const PARTY_CHAT_TEXT_COOLDOWN: Duration = Duration::from_millis(300);
/// Minimum gap between one member's REACTIONS — a burst is capped visually
/// client-side anyway; this keeps the channel quiet server-side.
pub const PARTY_CHAT_REACTION_COOLDOWN: Duration = Duration::from_secs(1);
/// The reaction emoji set — the server-authoritative whitelist (a reaction
/// body must be exactly one of these). Mirrored by the web preset strip
/// (`party-constants.ts` `PARTY_REACTION_EMOJIS`); the server rejects
/// anything not in this set.
pub const PARTY_CHAT_REACTION_EMOJIS: &[&str] =
    &["❤️", "🔥", "😂", "👍", "😮", "😢", "😍", "🙏", "🎉", "😅"];

// ---------------------------------------------------------------------------
// Domain state
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PartyState {
    /// Ready gate open — seats join, mark ready, wait for Start.
    Lobby,
    /// Playback running; the server owns the timeline.
    Live,
}

/// A transport control intent from a participant (last writer wins).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PartyControl {
    Play,
    Pause,
    Seek { position: f64 },
}

/// What a chat entry is — a text message or a reaction emoji. A reaction is
/// ALSO a chat line client-side ("Noura reacted ❤️"): the animation is the
/// garnish, the feed is the record (accessibility, persistence in the ring,
/// backfill).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PartyChatKind {
    Text,
    Reaction,
}

/// One room-chat message. Throw-away by design: lives in the room's ring
/// buffer ([`PARTY_CHAT_RING_CAPACITY`]), rides the room channel as a
/// `party.chat` event, dies with the party — never persisted. `id` is the
/// room's monotonic message counter: the single order source for every client
/// (wall clocks differ and SSE arrival order is per-connection).
#[derive(Debug, Clone, Serialize)]
pub struct PartyChatMessage {
    pub id: u64,
    pub kind: PartyChatKind,
    pub user_id: UserId,
    /// Seat-snapshot display name at send time (same snapshot rule as every
    /// other room event).
    pub display_name: String,
    /// Seat-snapshot avatar key at send time (same snapshot rule).
    pub avatar_key: Option<String>,
    /// The text body, or the reaction emoji (whitelisted).
    pub body: String,
}

/// One seat = one user. A user holds at most one seat per party.
pub struct Seat {
    pub user_id: UserId,
    /// Snapshot at join (a rename mid-party shows stale in room events until
    /// the next detail fetch — accepted, display-only).
    pub display_name: String,
    /// The viewer profile's avatar key, snapshot at join (ADR-072).
    pub avatar_key: Option<String>,
    pub ready: bool,
    /// Live party-SSE connections for this user; Connected while > 0. The SSE
    /// route owns this counter (plan §7.6).
    pub connections: u32,
    /// Grace clock: set when `connections` drops to 0 (or at join, before the
    /// first SSE opens) and cleared when a connection establishes. The sweep
    /// evicts a seat when this is older than `PARTY_SEAT_DISCONNECT_GRACE`.
    pub away_since: Option<Instant>,
    /// When the sweep last re-validated this seat's ongoing access. The
    /// throttle clock for the entitlement pass (see
    /// [`PARTY_ENTITLEMENT_RECHECK`]); also advanced by a successful
    /// connect-time check so a freshly reconnected seat isn't immediately
    /// re-probed.
    pub last_entitlement_check: Option<Instant>,
}

impl Seat {
    fn connected(&self) -> bool {
        self.connections > 0
    }
}

/// The shared session's playback timeline — the server clock.
pub struct PartySession {
    /// The shared HLS session id (segments any participant may fetch).
    pub session_id: String,
    /// Media-time window anchor of the current session: media time 0 == this
    /// content position. Re-mints move it.
    pub session_start_seconds: f64,
    /// Ladder tier names (the quality selector's option labels).
    pub tier_names: Vec<String>,
    pub playing: bool,
    /// Timeline position at `base_timestamp`.
    pub base_seconds: f64,
    pub base_timestamp: Instant,
    /// Who paused last — for the "paused by X" pill; cleared on resume.
    pub paused_by: Option<UserId>,
}

impl PartySession {
    /// The authoritative position at `now` — the server clock.
    pub fn position_at(&self, now: Instant) -> f64 {
        if self.playing {
            self.base_seconds + (now - self.base_timestamp).as_secs_f64()
        } else {
            self.base_seconds
        }
    }

    fn recompute_base(&mut self, now: Instant) {
        self.base_seconds = self.position_at(now);
        self.base_timestamp = now;
    }
}

/// A party room. All mutation happens through `Arc<Mutex<Party>>` in the
/// registry; the broadcast sender lives here so state changes can push the
/// authoritative snapshot to exactly this room's subscribers.
pub struct Party {
    pub id: PartyId,
    pub item_id: ItemId,
    /// Snapshot at create (lobby/discovery labels; a metadata rename
    /// mid-party is not re-fetched per event).
    pub item_title: String,
    /// Probed duration from the mint response; 0 while Lobby or unprobed.
    pub duration_seconds: f64,
    pub created_by: UserId,
    pub created_by_name: String,
    pub created_by_avatar_key: Option<String>,
    pub state: PartyState,
    /// Join order — display order for the seat stack.
    pub seats: Vec<Seat>,
    pub session: Option<PartySession>,
    /// The member whose identity mints/ends the shared session. Used for
    /// internal teardown only — NOT transferred on departure (serving is
    /// member-scoped, and the per-user permit is party-keyed, so no personal
    /// cap is pinned by a departed owner).
    pub hls_owner: Option<UserId>,
    /// The owner's identity snapshot at first mint, reused for re-mints (the
    /// owner may have left by then). PIN overrides are per-device and
    /// deliberately not re-evaluated mid-party.
    pub hls_owner_is_admin: bool,
    pub hls_owner_restriction: Option<ContentRestriction>,
    /// Consecutive failed re-mints (the sweep recovers a crashed session);
    /// reset on success. Past the ceiling the party ends `stream_failed`.
    pub mint_failures: u32,
    /// Monotonic per-room message counter — the chat's single order source.
    chat_seq: u64,
    /// Room-chat ring buffer (bounded — [`PARTY_CHAT_RING_CAPACITY`]); the
    /// detail view exposes it as `recent_chat` for backfill.
    pub chat: VecDeque<PartyChatMessage>,
    /// Last send time per member — the anti-flood cooldown clock (see
    /// [`PARTY_CHAT_TEXT_COOLDOWN`]/[`PARTY_CHAT_REACTION_COOLDOWN`]).
    chat_cooldowns: HashMap<UserId, Instant>,
    /// Per-party async lock serializing every shared-session replacement
    /// (Start, control-driven re-mints, the sweep's crash recovery, and
    /// teardown) across their ops awaits — see `session_op()`. The party has
    /// ONE authoritative session; two concurrent re-mints must never both
    /// end the old session and mint over each other.
    session_op: Arc<Mutex<()>>,
    pub created_at: Instant,
    tx: broadcast::Sender<(String, String)>,
}

// ---------------------------------------------------------------------------
// Views — serializable projections handed to the API layer and room events
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
pub struct PartyMemberView {
    pub user_id: UserId,
    pub display_name: String,
    pub avatar_key: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PartySeatView {
    pub user_id: UserId,
    pub display_name: String,
    pub avatar_key: Option<String>,
    pub ready: bool,
    pub connected: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct PartySessionView {
    pub session_id: String,
    pub session_start_seconds: f64,
    pub tier_names: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PartyTransportView {
    pub playing: bool,
    pub position_seconds: f64,
    pub paused_by: Option<PartyMemberView>,
    pub session: Option<PartySessionView>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PartyView {
    pub id: PartyId,
    pub item_id: ItemId,
    pub item_title: String,
    pub state: PartyState,
    pub created_by: PartyMemberView,
    pub seats: Vec<PartySeatView>,
    pub transport: Option<PartyTransportView>,
    pub duration_seconds: f64,
    /// The room's recent chat (bounded ring) — backfill for (re)joining
    /// members; the player renders it, the lobby ignores it.
    pub recent_chat: Vec<PartyChatMessage>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PartySummary {
    pub id: PartyId,
    pub item_id: ItemId,
    pub item_title: String,
    pub state: PartyState,
    pub seat_count: usize,
    pub created_by_name: String,
    pub created_by_avatar_key: Option<String>,
}

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

#[derive(Debug, Error)]
pub enum PartyError {
    #[error("party not found: {0}")]
    PartyNotFound(String),
    /// Item missing, restricted, or ungranted — same no-existence-leak stance
    /// as the stream routes (404, generic message).
    #[error("item not available")]
    ItemUnavailable(String),
    #[error("you are not a participant in this party")]
    NotAParticipant,
    #[error("you are already in this party on another device")]
    SeatTaken,
    #[error("this party is full")]
    PartyFull,
    #[error("this party is not playing")]
    PartyEnded,
    #[error("this party has already started")]
    AlreadyStarted,
    #[error("a participant no longer has access to this item: {0}")]
    ParticipantLostAccess(String),
    #[error("this item cannot be watched together")]
    InvalidItemKind,
    #[error("chat message is empty")]
    ChatEmpty,
    #[error("chat message is too long")]
    ChatTooLong,
    #[error("that reaction is not supported")]
    InvalidReaction,
    #[error("you are sending messages too quickly")]
    ChatThrottled,
    #[error("too many active parties — try again shortly")]
    RegistryFull,
    /// The caller already holds the per-user seat bound
    /// ([`PARTY_MAX_ACTIVE_ROOMS_PER_USER`]) — one user cannot squat the
    /// registry alone (gauntlet M3).
    #[error("you already have too many active parties — finish or leave one first")]
    TooManyActiveParties,
    /// The shared-HLS transcode slot is held (solo or another party) — the
    /// API surfaces this as the same 503-with-retry solo players get.
    #[error("another stream is currently being transcoded")]
    Busy,
    #[error(transparent)]
    Hls(#[from] HlsServiceError),
    #[error("database error: {0}")]
    Database(String),
    #[error("party error: {0}")]
    Internal(String),
}

impl From<ModelError> for PartyError {
    fn from(e: ModelError) -> Self {
        match e {
            ModelError::MediaItemNotFound(id) => PartyError::ItemUnavailable(id),
            ModelError::DatabaseError(msg) => PartyError::Database(msg),
            other => PartyError::Internal(other.to_string()),
        }
    }
}

impl From<ServiceError> for PartyError {
    fn from(e: ServiceError) -> Self {
        match e {
            ServiceError::Repository(repo) => PartyError::from(repo),
            other => PartyError::Internal(other.to_string()),
        }
    }
}

/// Map an HLS failure: a held slot surfaces as `Busy` (the API's 503 retry);
/// everything else passes through transparently.
fn map_hls_err(e: HlsServiceError) -> PartyError {
    match e {
        HlsServiceError::Busy => PartyError::Busy,
        other => PartyError::Hls(other),
    }
}

/// Whether a char is a Unicode bidi override/embedding/isolate control — the
/// Cf characters (`char::is_control` misses them) that let a message
/// visually REORDER inside its `dir="auto"` bubble: spoofing a system line,
/// another member's sender label, or hiding text inside benign-looking
/// content (gauntlet L4). Stripped with the Cc controls at send time.
/// Deliberately NOT stripping all Cf — ZWJ/joiner sequences are part of
/// legitimate emoji and script rendering — only the explicit direction
/// overrides (U+202A..E) and isolates (U+2066..9).
fn is_bidi_override(c: char) -> bool {
    matches!(
        c,
        '\u{202A}'
            | '\u{202B}'
            | '\u{202C}'
            | '\u{202D}'
            | '\u{202E}'
            | '\u{2066}'
            | '\u{2067}'
            | '\u{2068}'
            | '\u{2069}'
    )
}

// ---------------------------------------------------------------------------
// Registry
// ---------------------------------------------------------------------------

/// Shared room map: `PartyService` mutates rooms, `HlsService` reads
/// membership at serve time (no core-service cycle, plan §5.3).
#[derive(Clone, Default)]
pub struct PartyRegistry {
    rooms: Arc<RwLock<HashMap<PartyId, Arc<Mutex<Party>>>>>,
}

impl PartyRegistry {
    /// Whether the room currently exists — the HLS session task's idle-arm
    /// liveness probe (MAR-049): a party-owned session is reaped only once its
    /// room is gone, because presence supersedes the idle watchdog for the
    /// session's whole life. Sync in-memory read, never held across an await
    /// by callers.
    pub async fn room_exists(&self, party_id: &PartyId) -> bool {
        self.rooms.read().await.contains_key(party_id)
    }

    /// Whether `user_id` currently holds a seat — the HLS serving gate's
    /// membership check for party-owned sessions (plan §6.2). Sync in-memory
    /// read, never held across an await by callers.
    pub async fn contains_participant(&self, party_id: &PartyId, user_id: &UserId) -> bool {
        let rooms = self.rooms.read().await;
        let Some(room) = rooms.get(party_id) else {
            return false;
        };
        let party = room.lock().await;
        party.seats.iter().any(|s| &s.user_id == user_id)
    }

    /// Whether the room's timeline is currently playing — `Some(playing)`
    /// once the room is Live with a shared session, `None` when the room is
    /// gone or still in its Lobby. The HLS pause-watchdog resume gate
    /// consults this (MAR-049): a PAUSED room's suspended transcode must stay
    /// suspended even when segment requests arrive — a member joining a
    /// paused party only renders the frozen frame from already-transcoded
    /// segments, and waking the encoder for that is pure waste. Same sync
    /// in-memory read discipline as [`Self::contains_participant`].
    pub async fn transport_playing(&self, party_id: &PartyId) -> Option<bool> {
        let rooms = self.rooms.read().await;
        let room = rooms.get(party_id)?;
        let party = room.lock().await;
        party.session.as_ref().map(|s| s.playing)
    }
}

// ---------------------------------------------------------------------------
// Session ops — the slice of HlsService a party performs, abstracted for
// tests (a fake avoids spawning ffmpeg in unit tests)
// ---------------------------------------------------------------------------

pub trait PartySessionOps: Send + Sync {
    fn start_playback_session<'a>(
        &'a self,
        stream: &'a StreamService,
        playback: &'a PlaybackService,
        events: &'a EventBus,
        request: PlaybackRequest,
        options: HlsSessionOptions,
    ) -> BoxFuture<'a, Result<StartedHlsSession, HlsServiceError>>;
    fn end_session<'a>(
        &'a self,
        session_id: &'a str,
        user_id: &'a UserId,
        is_admin: bool,
    ) -> BoxFuture<'a, Result<(), HlsServiceError>>;
    fn session_completed<'a>(&'a self, session_id: &'a str) -> BoxFuture<'a, Option<bool>>;
    /// Drop the per-user transcode permit the party's sessions held. Called
    /// by teardown only (under the session-op lock, never followed by a
    /// re-mint); implementations without a permit map no-op.
    fn prune_party_permit<'a>(&'a self, party_id: &'a PartyId) -> BoxFuture<'a, ()>;
}

impl PartySessionOps for HlsService {
    fn start_playback_session<'a>(
        &'a self,
        stream: &'a StreamService,
        playback: &'a PlaybackService,
        events: &'a EventBus,
        request: PlaybackRequest,
        options: HlsSessionOptions,
    ) -> BoxFuture<'a, Result<StartedHlsSession, HlsServiceError>> {
        Box::pin(async move {
            HlsService::start_playback_session(self, stream, playback, events, request, options)
                .await
        })
    }

    fn end_session<'a>(
        &'a self,
        session_id: &'a str,
        user_id: &'a UserId,
        is_admin: bool,
    ) -> BoxFuture<'a, Result<(), HlsServiceError>> {
        Box::pin(async move { HlsService::end_session(self, session_id, user_id, is_admin).await })
    }

    fn session_completed<'a>(&'a self, session_id: &'a str) -> BoxFuture<'a, Option<bool>> {
        Box::pin(async move { HlsService::session_completed(self, session_id).await })
    }

    fn prune_party_permit<'a>(&'a self, party_id: &'a PartyId) -> BoxFuture<'a, ()> {
        Box::pin(async move { HlsService::prune_party_permit(self, party_id).await })
    }
}

// ---------------------------------------------------------------------------
// Service
// ---------------------------------------------------------------------------

/// Who is acting (ADR-020): the authenticated user plus the restriction
/// derived from their auth session (PIN override included) — exactly what the
/// stream/HLS routes build from `AuthUser`.
#[derive(Debug, Clone)]
pub struct PartyActor {
    pub user_id: UserId,
    pub is_admin: bool,
    /// The viewer profile's display name — the party identity source (ADR-072).
    pub display_name: String,
    /// The viewer profile's avatar key — carried into the seat snapshot.
    pub avatar_key: Option<String>,
    pub restriction: Option<ContentRestriction>,
}

/// Everything a mint/re-mint of the shared session needs, captured under the
/// room lock so the ffmpeg await runs lock-free.
#[derive(Clone)]
struct MintSpec {
    item_id: ItemId,
    party_id: PartyId,
    /// The member the session is minted under (technical owner).
    owner: UserId,
    owner_is_admin: bool,
    owner_restriction: Option<ContentRestriction>,
    /// The room's last-known content duration (from the previous mint
    /// response); 0 before the first mint. Used to cap re-mint anchors so a
    /// session never starts with less than `PARTY_MINT_END_RUNWAY_S` of
    /// content left (a zero-runway mint produces no segments and stalls
    /// every member at loading).
    duration_seconds: f64,
}

impl MintSpec {
    /// Party sessions are keyed to the party, never to the starter: the
    /// per-user permit and same-client replacement both use this id.
    fn client_key(&self) -> String {
        party_permit_key(&self.party_id)
    }

    fn options(&self, start_seconds: f64) -> HlsSessionOptions {
        HlsSessionOptions {
            start_seconds,
            client_id: Some(self.client_key()),
            party_id: Some(self.party_id.clone()),
            per_user_permit_key: Some(self.client_key()),
        }
    }
}

/// Party use cases. Cheap to clone (pool + registry + ops are all Arc).
#[derive(Clone)]
pub struct PartyService {
    pool: SqlitePool,
    registry: PartyRegistry,
    ops: Arc<dyn PartySessionOps>,
    /// Presence-only lifecycle events on the GLOBAL `/api/v1/events` fan-out
    /// (MAR-049): `party.created` on create, `party.ended` on every room
    /// removal. Discovery is for non-members — members have the per-party
    /// room channel — so the payloads carry party id/item/state only, never
    /// transport. `None` (default: tests, embedded use) disables the events.
    presence: Option<tokio::sync::broadcast::Sender<(String, String)>>,
}

impl PartyService {
    /// Create a party service. The default ops wrap a default `HlsService`;
    /// the binary and tests override with `with_session_ops` (config-backed
    /// instance / fake respectively).
    pub fn new(pool: SqlitePool, registry: PartyRegistry) -> Self {
        let default_hls = HlsService::new(PathBuf::from("./data/hls"), 3600, 1, 1);
        Self {
            pool,
            registry,
            ops: Arc::new(default_hls),
            presence: None,
        }
    }

    pub fn with_session_ops(mut self, ops: impl PartySessionOps + 'static) -> Self {
        self.ops = Arc::new(ops);
        self
    }

    /// Publish presence events onto the given broadcast channel (the same
    /// `(name, payload)` wire shape the room channel and the global SSE
    /// fan-out use). The binary wires the AppState `event_broadcast` sender
    /// here; tests can wire a private channel and observe the events.
    pub fn with_presence_events(
        mut self,
        tx: tokio::sync::broadcast::Sender<(String, String)>,
    ) -> Self {
        self.presence = Some(tx);
        self
    }

    pub fn registry(&self) -> PartyRegistry {
        self.registry.clone()
    }

    // -- Views & events -------------------------------------------------------

    fn transport_view(party: &Party, now: Instant) -> Option<PartyTransportView> {
        let session = party.session.as_ref()?;
        Some(PartyTransportView {
            playing: session.playing,
            position_seconds: session.position_at(now),
            paused_by: session.paused_by.as_ref().and_then(|uid| {
                party
                    .seats
                    .iter()
                    .find(|s| &s.user_id == uid)
                    .map(|s| PartyMemberView {
                        user_id: s.user_id.clone(),
                        display_name: s.display_name.clone(),
                        avatar_key: s.avatar_key.clone(),
                    })
            }),
            session: Some(PartySessionView {
                session_id: session.session_id.clone(),
                session_start_seconds: session.session_start_seconds,
                tier_names: session.tier_names.clone(),
            }),
        })
    }

    /// The seat stack as a view — shared by the full party view and the
    /// `party.updated` event payload (which needs ONLY the seats, and must not
    /// clone the chat ring to get them).
    fn seat_views(party: &Party) -> Vec<PartySeatView> {
        party
            .seats
            .iter()
            .map(|s| PartySeatView {
                user_id: s.user_id.clone(),
                display_name: s.display_name.clone(),
                avatar_key: s.avatar_key.clone(),
                ready: s.ready,
                connected: s.connected(),
            })
            .collect()
    }

    fn view(party: &Party, now: Instant) -> PartyView {
        PartyView {
            id: party.id.clone(),
            item_id: party.item_id.clone(),
            item_title: party.item_title.clone(),
            state: party.state,
            created_by: PartyMemberView {
                user_id: party.created_by.clone(),
                display_name: party.created_by_name.clone(),
                avatar_key: party.created_by_avatar_key.clone(),
            },
            seats: Self::seat_views(party),
            transport: Self::transport_view(party, now),
            duration_seconds: party.duration_seconds,
            recent_chat: party.chat.iter().cloned().collect(),
        }
    }

    fn summary(party: &Party) -> PartySummary {
        PartySummary {
            id: party.id.clone(),
            item_id: party.item_id.clone(),
            item_title: party.item_title.clone(),
            state: party.state,
            // "Watching" count for discovery surfaces (nav indicator, item-page
            // join affordance): CONNECTED seats only. A seat is connected while
            // its player's room SSE is open — members parked on a live room's
            // lobby no longer arm it (MAR-049), so an away/limbo seat never
            // inflates the number.
            seat_count: party.seats.iter().filter(|s| s.connected()).count(),
            created_by_name: party.created_by_name.clone(),
            created_by_avatar_key: party.created_by_avatar_key.clone(),
        }
    }

    /// Push one room event. The channel name rides alongside the payload (the
    /// SSE route forwards both) and the payload embeds it too — same
    /// redundancy as the global event fan-out, so clients can key off either.
    fn broadcast(party: &Party, name: &'static str, payload: Value) {
        // No receivers (a room between connects, or a create-time announce
        // before any SSE opened): skip serialization + send entirely.
        if party.tx.receiver_count() == 0 {
            return;
        }
        let payload = serde_json::to_string(&payload).unwrap_or_else(|_| "{}".into());
        let _ = party.tx.send((name.to_owned(), payload));
    }

    fn updated_payload(party: &Party, now: Instant) -> Value {
        json!({
            "event": "party.updated",
            "state": party.state,
            "seats": Self::seat_views(party),
            "transport": Self::transport_view(party, now),
        })
    }

    fn transport_payload(party: &Party, now: Instant) -> Value {
        json!({
            "event": "party.transport",
            "transport": Self::transport_view(party, now),
        })
    }

    fn chat_payload(message: &PartyChatMessage) -> Value {
        json!({ "event": "party.chat", "message": message })
    }

    fn ended_payload(reason: &'static str) -> Value {
        json!({ "event": "party.ended", "reason": reason })
    }

    /// Presence payload for the GLOBAL `/api/v1/events` fan-out — party id /
    /// item / state only. Members get their state over the per-party room
    /// channel; this feed exists for non-member discovery, so transport
    /// never travels here (design §5).
    fn presence_payload(event: &'static str, party: &Party) -> String {
        serde_json::to_string(&json!({
            "event": event,
            "party_id": party.id.to_string(),
            "item_id": party.item_id.to_string(),
            "state": party.state,
        }))
        .unwrap_or_else(|_| "{}".into())
    }

    /// Send one presence event (no-op without a wired channel). Best-effort:
    /// a full channel or zero receivers drops the event — the web poll is the
    /// backstop either way.
    async fn send_presence(&self, room: &Arc<Mutex<Party>>, event: &'static str) {
        let Some(tx) = &self.presence else {
            return;
        };
        let payload = {
            let party = room.lock().await;
            Self::presence_payload(event, &party)
        };
        let _ = tx.send((event.to_string(), payload));
    }

    // -- Access ---------------------------------------------------------------

    /// The shared single-item gate: exists + not missing + MAR-033 grant +
    /// parental restriction — the same semantics the stream routes apply
    /// (`resolve_metadata` minus the technical-info fetch parties don't
    /// need). Restricted/ungranted/missing items report `ItemUnavailable`
    /// (404, no existence leak).
    async fn ensure_visible(
        &self,
        item: &MediaItem,
        is_admin: bool,
        user_id: &UserId,
        restriction: Option<&ContentRestriction>,
    ) -> Result<(), PartyError> {
        if item.missing_since.is_some() {
            return Err(PartyError::ItemUnavailable(item.id.to_string()));
        }
        if !is_admin
            && !access::can_access_library(&self.pool, false, user_id, &item.library_id).await?
        {
            return Err(PartyError::ItemUnavailable(item.id.to_string()));
        }
        if let Err(e) = assert_item_viewable(&self.pool, restriction, item.id.clone()).await {
            return Err(PartyError::from(e));
        }
        Ok(())
    }

    async fn item_title(&self, item: &MediaItem) -> String {
        media_metadata::find_optional_by_media_item_id(&self.pool, item.id.clone())
            .await
            .ok()
            .flatten()
            .map(|meta| meta.title)
            .unwrap_or_else(|| {
                std::path::Path::new(&item.path)
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| item.id.to_string())
            })
    }

    /// The lobby/discovery label for a party's item, snapshotted at create.
    /// Movies keep their plain title; a TV episode carries its SHOW and season
    /// context — `Example Title (S1E1): Tape 1, Side A` — so the nav list,
    /// the lobby and the player never show a bare episode title with no show
    /// or season. The episode name rides the metadata row when one exists (no
    /// provider-title file-stem fallback is composed in — that would read
    /// `Show (S1E1): Example Title S01E01`); the label degrades to `Show
    /// (S1E1)` otherwise. Missing season/show rows fall back to the plain
    /// title rather than blocking a party.
    async fn party_item_label(&self, item: &MediaItem) -> String {
        let (Some(season_id), Some(episode_number)) = (&item.season_id, item.episode_number) else {
            return self.item_title(item).await;
        };
        let episode_name =
            media_metadata::find_optional_by_media_item_id(&self.pool, item.id.clone())
                .await
                .ok()
                .flatten()
                .and_then(|meta| (!meta.title.trim().is_empty()).then_some(meta.title));
        let Ok(season) = tv_season::find_by_id(&self.pool, season_id.clone()).await else {
            return self.item_title(item).await;
        };
        let Ok(show) = tv_show::find_by_id(&self.pool, season.show_id.clone()).await else {
            return self.item_title(item).await;
        };
        let label = format!(
            "{} (S{}E{})",
            show.title, season.season_number, episode_number
        );
        match episode_name {
            Some(name) => format!("{label}: {name}"),
            None => label,
        }
    }

    /// The ONE entitlement rule for room membership and powers (join, Start,
    /// control, SSE connect, sweep — every seat gate in this module): rebuild
    /// the member's admin/rating from their CURRENT DB row — a seat snapshots
    /// only display_name, while grants and rating configs change — and re-run
    /// the item gate. Deliberately DURABLE-ROW only: a PIN override is
    /// per-device/session, and a shared room cannot rely on any one member's
    /// session state (the same stance `start` documents for its bulk
    /// pre-mint check). `Err` is either a clean "no longer allowed" verdict
    /// or a transient DB problem; callers distinguish via
    /// [`entitlement_check_transient`] so a DB blip never evicts a room.
    async fn seat_still_entitled(
        &self,
        item: &MediaItem,
        user_id: &UserId,
    ) -> Result<(), PartyError> {
        let row = match user::find_by_id(&self.pool, user_id.clone()).await {
            Ok(row) => row,
            // A deleted account is a clean denial, NOT a transient DB
            // problem: UserNotFound would otherwise land in `Internal` via
            // `From` and ride the fail-open path forever — a ghost seat that
            // can never be evicted and keeps its room (and transcode slot)
            // alive.
            Err(ModelError::UserNotFound(_)) => {
                return Err(PartyError::ParticipantLostAccess(user_id.to_string()));
            }
            Err(e) => return Err(e.into()),
        };
        let profile =
            match crate::models::profile::find_by_user_id(&self.pool, user_id.clone()).await {
                Ok(profile) => profile,
                Err(ModelError::ProfileNotFound(_)) => {
                    return Err(PartyError::ParticipantLostAccess(user_id.to_string()));
                }
                Err(e) => return Err(e.into()),
            };
        let restriction = ContentRestriction::for_session(
            row.is_admin,
            profile.max_content_rating.as_deref(),
            false,
        );
        self.ensure_visible(item, row.is_admin, user_id, restriction.as_ref())
            .await
    }

    /// Whether an entitlement-check failure is a transient DB problem (the
    /// database blinked) rather than a clean denial — the sweep must not
    /// mass-evict a room because of one.
    fn entitlement_check_transient(err: &PartyError) -> bool {
        matches!(err, PartyError::Database(_) | PartyError::Internal(_))
    }

    /// Remove a seat and broadcast the room change; tears the room down when
    /// the seat was the last. The connect gate's eviction shares this with
    /// `leave`, minus its not-a-participant error (the sweep re-implements the
    /// shape inline so one lock covers the whole room pass).
    async fn drop_seat(&self, party_id: &PartyId, user_id: &UserId) {
        let room = match self.room(party_id).await {
            Ok(room) => room,
            Err(_) => return,
        };
        let empty = {
            let mut party = room.lock().await;
            let before = party.seats.len();
            party.seats.retain(|s| &s.user_id != user_id);
            if party.seats.len() != before {
                // The member's seat bookkeeping dies with the seat — including
                // the chat anti-flood clock, so a fast re-join is never
                // throttled by a ghost entry.
                party.chat_cooldowns.remove(user_id);
                let now = Instant::now();
                Self::broadcast(&party, "party.updated", Self::updated_payload(&party, now));
            }
            party.seats.is_empty()
        };
        if empty {
            self.teardown(party_id).await;
        }
    }

    // -- Room plumbing ----------------------------------------------------------

    async fn room(&self, party_id: &PartyId) -> Result<Arc<Mutex<Party>>, PartyError> {
        let rooms = self.registry.rooms.read().await;
        rooms
            .get(party_id)
            .cloned()
            .ok_or_else(|| PartyError::PartyNotFound(party_id.to_string()))
    }

    /// The party's session-operation lock. Every flow that ends and/or mints
    /// the shared session — Start, a control-driven re-mint, the sweep's
    /// crashed-session recovery, and teardown — holds it across the ops
    /// awaits. Serializing those flows keeps the ONE-session invariant: two
    /// concurrent far-seeks can't both end the same old session and mint over
    /// each other (the HLS same-client replacement would cancel one of the
    /// new sessions, leaving `Party.session` pointing at a dead id), and a
    /// teardown can't land between a re-mint's end and its apply to orphan
    /// the freshly minted session.
    async fn session_op(&self, room: &Arc<Mutex<Party>>) -> Arc<Mutex<()>> {
        room.lock().await.session_op.clone()
    }

    async fn remove(&self, party_id: &PartyId) {
        // Snapshot the presence payload before removal — the event announces
        // the room's disappearance to non-members on the global feed.
        let presence = if self.presence.is_some() {
            let room = self.room(party_id).await.ok();
            match room {
                Some(room) => {
                    let payload = {
                        let party = room.lock().await;
                        Self::presence_payload("party.ended", &party)
                    };
                    Some(("party.ended".to_string(), payload))
                }
                None => None,
            }
        } else {
            None
        };
        self.registry.rooms.write().await.remove(party_id);
        if let (Some(tx), Some((name, payload))) = (&self.presence, presence) {
            let _ = tx.send((name, payload));
        }
    }

    async fn room_ids(&self) -> Vec<PartyId> {
        self.registry.rooms.read().await.keys().cloned().collect()
    }

    /// Rooms in which `user_id` currently holds a seat — the per-user active
    /// bound (gauntlet M3). Registry snapshot under its read lock, then one
    /// room lock at a time in the module's registry→room order; no lock is
    /// held across the pass, so this cannot deadlock with a room's own flows.
    /// Best-effort at join (a concurrent join to another room can slip past);
    /// the registry write-lock check in `create` is the strict gate.
    async fn seats_in_rooms(&self, user_id: &UserId) -> usize {
        let rooms: Vec<Arc<Mutex<Party>>> = {
            let rooms = self.registry.rooms.read().await;
            rooms.values().cloned().collect()
        };
        let mut count = 0usize;
        for room in rooms {
            let party = room.lock().await;
            if party.seats.iter().any(|s| s.user_id == *user_id) {
                count += 1;
            }
        }
        count
    }

    /// End the shared session if one is live, then drop the room. Called when
    /// the last seat leaves (explicit or sweep) — an abandoned stream must
    /// not hold the transcode slot. Serialized against in-flight re-mints via
    /// the session-op lock, so the teardown ends the session the room CURRENTLY
    /// has (a re-mint that completed while we waited) and can't orphan one
    /// that is mid-flight.
    async fn teardown(&self, party_id: &PartyId) {
        let Ok(room) = self.room(party_id).await else {
            return;
        };
        let op = self.session_op(&room).await;
        let _guard = op.lock().await;
        let spec = {
            let room = self.room(party_id).await.ok();
            let Some(room) = room.as_ref() else {
                return;
            };
            let party = room.lock().await;
            let session_id = party.session.as_ref().map(|s| s.session_id.clone());
            let owner = party.hls_owner.clone();
            let is_admin = party.hls_owner_is_admin;
            session_id
                .zip(owner)
                .map(|(sid, owner)| (sid, owner, is_admin))
        };
        if let Some((session_id, owner, is_admin)) = spec {
            let _ = self.ops.end_session(&session_id, &owner, is_admin).await;
            // Party rooms churn: drop the per-user permit entry the session's
            // key held (solo entries are bounded by the user table; party
            // entries would otherwise accumulate forever). Safe here because
            // the op lock serializes every mint/end for this room — no
            // re-mint can re-acquire the key after this point (the prune race
            // `cleanup_expired` documents needs a concurrent acquire).
            self.ops.prune_party_permit(party_id).await;
        }
        self.remove(party_id).await;
    }

    /// Snapshot the data a mint needs, under the lock. The caller applies the
    /// result after the ops await (re-locking to mutate/broadcast).
    async fn mint_spec(&self, party_id: &PartyId) -> Result<MintSpec, PartyError> {
        let room = self.room(party_id).await?;
        let party = room.lock().await;
        Ok(MintSpec {
            item_id: party.item_id.clone(),
            party_id: party.id.clone(),
            owner: party.hls_owner.clone().ok_or(PartyError::PartyEnded)?,
            owner_is_admin: party.hls_owner_is_admin,
            owner_restriction: party.hls_owner_restriction.clone(),
            duration_seconds: party.duration_seconds,
        })
    }

    /// Mint (or re-mint) the shared session at `start_seconds` and apply it to
    /// the room. Runs the ops without the room lock; re-locks to apply. The
    /// transport state (`playing`/`paused_by`) is read from the room's CURRENT
    /// session AT APPLY TIME — never snapshotted before the ops await: a
    /// play/pause landing while the mint runs mutates that object (the
    /// control fast path does not take the session-op lock), and a stale
    /// snapshot would overwrite the room with the pre-mint state (a pause
    /// during crash recovery or a far-seek re-mint snapping the room back to
    /// playing).
    // (gauntlet M8: no such ADR-020 allowance exists — the stream routes'
    // long signatures are Axum extractor contracts, not a private-service
    // precedent; the collaborator trio is threaded as-is and kept honest by
    // the module's own lock discipline).
    async fn apply_mint(
        &self,
        party_id: &PartyId,
        start_seconds: f64,
        stream: &StreamService,
        playback: &PlaybackService,
        events: &EventBus,
    ) -> Result<(), PartyError> {
        let spec = self.mint_spec(party_id).await?;
        // Cap the mint anchor so the session always has content left (see
        // `PARTY_MINT_END_RUNWAY_S`): a far-seek or crash recovery anchored
        // in the final second would otherwise produce a zero-segment session
        // and stall every member at loading. The first mint (Start) has no
        // known duration yet and always starts at 0 — unaffected.
        let start_seconds = if spec.duration_seconds > 0.0 {
            start_seconds.clamp(
                0.0,
                (spec.duration_seconds - PARTY_MINT_END_RUNWAY_S).max(0.0),
            )
        } else {
            start_seconds
        };
        let started = self
            .ops
            .start_playback_session(
                stream,
                playback,
                events,
                PlaybackRequest {
                    item_id: spec.item_id.clone(),
                    user_id: spec.owner.clone(),
                    is_admin: spec.owner_is_admin,
                    restriction: spec.owner_restriction.clone(),
                },
                spec.options(start_seconds),
            )
            .await
            .map_err(map_hls_err)?;

        let room = self.room(party_id).await?;
        let party = room.lock().await;
        if party.state != PartyState::Live {
            // The room ended (or was never Live) while we minted — compensate
            // so the orphaned transcode doesn't hold the slot.
            drop(party);
            let _ = self
                .ops
                .end_session(&started.info.session_id, &spec.owner, spec.owner_is_admin)
                .await;
            return Err(PartyError::PartyEnded);
        }
        // Last-writer-wins transport state: read from the session the room
        // CURRENTLY has — a control that landed during the ops await above
        // mutated it and must not be overwritten by a pre-await snapshot.
        let (playing, paused_by) = party
            .session
            .as_ref()
            .map(|s| (s.playing, s.paused_by.clone()))
            .unwrap_or((true, None));
        let mut party = party;
        let now = Instant::now();
        party.duration_seconds = started.duration_seconds;
        party.mint_failures = 0;
        party.session = Some(PartySession {
            session_id: started.info.session_id.clone(),
            session_start_seconds: started.start_seconds,
            tier_names: started
                .info
                .tiers
                .iter()
                .map(|t| t.name.to_string())
                .collect(),
            playing,
            base_seconds: started.start_seconds,
            base_timestamp: now,
            paused_by,
        });
        Self::broadcast(
            &party,
            "party.transport",
            Self::transport_payload(&party, now),
        );
        Ok(())
    }

    // -- Public use cases ------------------------------------------------------

    /// Create a party for an item in a Lobby state — or return the EXISTING
    /// room for the same item (MAR-049: two people clicking "watch together"
    /// on one item at the same time must end up in ONE room — the second
    /// creator lands in the first room's lobby as a non-member and joins). No
    /// HLS session is minted — minting is lazy at Start, so an open lobby
    /// never holds a slot.
    pub async fn create(
        &self,
        actor: &PartyActor,
        item_id: ItemId,
    ) -> Result<PartyView, PartyError> {
        // Visibility FIRST, kind gate second (gauntlet L7): a music item in a
        // library the caller cannot see must read as the same 404 as a hidden
        // movie — rejecting it as "not watchable together" (422) before the
        // visibility gate would turn create into a hidden-library kind oracle.
        let item = media_item::find_by_id(&self.pool, item_id.clone()).await?;
        self.ensure_visible(
            &item,
            actor.is_admin,
            &actor.user_id,
            actor.restriction.as_ref(),
        )
        .await?;
        if item.album_id.is_some() {
            // Parties are for video.
            return Err(PartyError::InvalidItemKind);
        }
        let title = self.party_item_label(&item).await;
        let id = PartyId::new();
        let (tx, _rx) = broadcast::channel(PARTY_ROOM_CHANNEL_CAPACITY);
        let room = Arc::new(Mutex::new(Party {
            id: id.clone(),
            item_id: item_id.clone(),
            item_title: title,
            duration_seconds: 0.0,
            created_by: actor.user_id.clone(),
            created_by_name: actor.display_name.clone(),
            created_by_avatar_key: actor.avatar_key.clone(),
            state: PartyState::Lobby,
            seats: vec![Seat {
                user_id: actor.user_id.clone(),
                display_name: actor.display_name.clone(),
                avatar_key: actor.avatar_key.clone(),
                ready: false,
                connections: 0,
                // Grace from creation: a creator whose room SSE never opens
                // (crash between create and connect) is swept, not leaked. The
                // client's SSE opens ~1 s later and clears it.
                away_since: Some(Instant::now()),
                last_entitlement_check: None,
            }],
            session: None,
            hls_owner: None,
            hls_owner_is_admin: actor.is_admin,
            hls_owner_restriction: actor.restriction.clone(),
            mint_failures: 0,
            chat_seq: 0,
            chat: VecDeque::new(),
            chat_cooldowns: HashMap::new(),
            session_op: Arc::new(Mutex::new(())),
            created_at: Instant::now(),
            tx,
        }));
        // The check-and-insert is ONE write-lock section: the room-cap bound
        // and the one-room-per-item invariant must both be atomic under
        // concurrent creators (a read-then-insert race would let concurrent
        // creators all observe `MAX - 1` and overflow the bound, or mint two
        // rooms for one item). Existing rooms are returned before the cap is
        // consulted — a full registry must still surface an existing room for
        // this item (join affordance) instead of failing the create.
        {
            let mut rooms = self.registry.rooms.write().await;
            // A create-or-return must never dedupe onto a room that is already
            // EMPTY and mid-teardown (the last seat's leave/sweep leaves the
            // room in the registry across the end-session ops await) — the
            // creator's join would race the removal. Empty rooms are worthless
            // to return: insert a fresh one (the doomed entry's removal is
            // serialized under the same registry write lock).
            let mut my_seats = 0usize;
            for existing in rooms.values() {
                let party = existing.lock().await;
                if party.item_id == item_id && !party.seats.is_empty() {
                    let mut view = Self::view(&party, Instant::now());
                    if !party.seats.iter().any(|s| s.user_id == actor.user_id) {
                        // The dedupe return is NOT a seat grant — the caller
                        // lands in the existing room's lobby as a viewer, so
                        // the chat ring is seat-gated exactly as `get` does
                        // (gauntlet M1): the response never carries a
                        // conversation the caller is not part of.
                        view.recent_chat = Vec::new();
                    }
                    return Ok(view);
                }
                if party.seats.iter().any(|s| s.user_id == actor.user_id) {
                    my_seats += 1;
                }
            }
            // Per-user bound (gauntlet M3): the insert below seats the
            // creator, so it must not push them past the cap — one user
            // cannot fill the registry alone by opening a room per viewable
            // item and holding each alive with an SSE connection.
            if my_seats >= PARTY_MAX_ACTIVE_ROOMS_PER_USER {
                return Err(PartyError::TooManyActiveParties);
            }
            if rooms.len() >= PARTY_MAX_ROOMS {
                return Err(PartyError::RegistryFull);
            }
            rooms.insert(id.clone(), room.clone());
        }
        let party = room.lock().await;
        let view = Self::view(&party, Instant::now());
        Self::broadcast(
            &party,
            "party.updated",
            Self::updated_payload(&party, Instant::now()),
        );
        drop(party);
        // Presence: a new room appeared for non-members (nav indicator /
        // item-page join affordance) — the creator's own client already has
        // the detail from the response.
        self.send_presence(&room, "party.created").await;
        Ok(view)
    }

    /// Parties the actor may join — those whose item they can see. The access
    /// filter runs server-side (the discoverable-join policy).
    pub async fn list(&self, actor: &PartyActor) -> Vec<PartySummary> {
        // Snapshot every room under the registry read lock, then run the
        // visibility filter in BATCHED DB passes — one item query and one
        // grant query for the whole registry instead of an N+1 per room
        // (gauntlet M5). Rooms are capped at PARTY_MAX_ROOMS, so the batch is
        // bounded. A RESTRICTED actor's per-room rating probe (below) remains
        // one metadata query per candidate room — bounded by the same cap at
        // discovery-poll cadence; acceptable, documented (gauntlet L2).
        let rooms: Vec<Arc<Mutex<Party>>> = {
            let rooms = self.registry.rooms.read().await;
            rooms.values().cloned().collect()
        };
        let candidates: Vec<(PartyId, ItemId)> = {
            let mut out = Vec::with_capacity(rooms.len());
            for room in &rooms {
                let party = room.lock().await;
                out.push((party.id.clone(), party.item_id.clone()));
            }
            out
        };
        let item_ids: Vec<ItemId> = candidates.iter().map(|(_, id)| id.clone()).collect();
        let items: HashMap<ItemId, MediaItem> =
            match media_item::find_by_ids(&self.pool, &item_ids).await {
                Ok(items) => items.into_iter().map(|i| (i.id.clone(), i)).collect(),
                // The DB is unreachable — list nothing rather than a
                // half-verified registry (same fail-closed stance as the
                // serving gate).
                Err(_) => return Vec::new(),
            };
        // The actor's granted libraries, fetched once: the per-room gate then
        // becomes set lookups. Admins are granted everything.
        let granted: HashSet<LibraryId> = if actor.is_admin {
            HashSet::new()
        } else {
            match access::granted_library_ids(&self.pool, &actor.user_id).await {
                Ok(granted) => granted,
                Err(_) => return Vec::new(),
            }
        };
        let restriction = actor.restriction.as_ref();
        let mut visible: Vec<PartyId> = Vec::with_capacity(candidates.len());
        for (party_id, item_id) in candidates {
            // Mirror `ensure_visible`'s rules over the batched rows.
            let Some(item) = items.get(&item_id) else {
                continue;
            };
            if item.missing_since.is_some() {
                continue;
            }
            if !actor.is_admin && !granted.contains(&item.library_id) {
                continue;
            }
            if restriction.is_some()
                && assert_item_viewable(&self.pool, restriction, item_id)
                    .await
                    .is_err()
            {
                continue;
            }
            visible.push(party_id);
        }
        let mut summaries = Vec::with_capacity(visible.len());
        for party_id in visible {
            // Re-resolve at summary time: the room may have been torn down
            // since the snapshot.
            let Ok(room) = self.room(&party_id).await else {
                continue;
            };
            let party = room.lock().await;
            summaries.push(Self::summary(&party));
        }
        summaries.sort_by(|a, b| a.created_by_name.cmp(&b.created_by_name));
        summaries
    }

    /// Party detail for anyone who can see the item (the lobby is a view —
    /// non-members may inspect and join it). Room chat is the exception: the
    /// ring backfill (`recent_chat`) is seat-gated like the channel itself, so
    /// a non-member inspecting the room never reads the members' chat.
    pub async fn get(
        &self,
        actor: &PartyActor,
        party_id: &PartyId,
    ) -> Result<PartyView, PartyError> {
        // Lock → snapshot → unlock → DB → re-lock (the module's lock
        // discipline): the room mutex must never be held across a DB await,
        // or a slow query stalls every SSE connect/disconnect, control,
        // ready, and leave for the whole room.
        let room = self.room(party_id).await?;
        let item_id = room.lock().await.item_id.clone();
        drop(room);
        let item = media_item::find_by_id(&self.pool, item_id).await?;
        self.ensure_visible(
            &item,
            actor.is_admin,
            &actor.user_id,
            actor.restriction.as_ref(),
        )
        .await?;
        let room = self.room(party_id).await?;
        let party = room.lock().await;
        let mut view = Self::view(&party, Instant::now());
        if !party.seats.iter().any(|s| s.user_id == actor.user_id) {
            // A seat is the chat's admission ticket (the same rule as the
            // room-SSE delivery): a viewer who has not joined sees the room,
            // never its messages.
            view.recent_chat = Vec::new();
        }
        Ok(view)
    }

    /// Join — Lobby or Live (a Live join lands at the current position).
    pub async fn join(
        &self,
        actor: &PartyActor,
        party_id: &PartyId,
    ) -> Result<PartyView, PartyError> {
        // Snapshot the item under the lock, run the DB admission check
        // lock-free, then re-lock to seat (re-validating — a concurrent join
        // may have taken the seat or filled the room in the gap, and the room
        // may have been torn down entirely). Admission uses the DURABLE row
        // rule (same as control/connect/sweep/start): a PIN-override session
        // can view the item alone, but a shared room is governed by the
        // member's stored ceiling — a seat must never be granted and then
        // instantly evicted by the connect gate it would have to pass.
        let room = self.room(party_id).await?;
        let item_id = room.lock().await.item_id.clone();
        drop(room);
        let item = media_item::find_by_id(&self.pool, item_id).await?;
        self.seat_still_entitled(&item, &actor.user_id).await?;
        let room = self.room(party_id).await?;
        // Per-user active-room bound (gauntlet M3), checked before this seat
        // is added. Best-effort here (the strict gate is create's registry
        // write-lock pass); the room caps + sweep bound the residual race.
        if self.seats_in_rooms(&actor.user_id).await >= PARTY_MAX_ACTIVE_ROOMS_PER_USER {
            return Err(PartyError::TooManyActiveParties);
        }
        let mut party = room.lock().await;
        if party.seats.iter().any(|s| s.user_id == actor.user_id) {
            return Err(PartyError::SeatTaken);
        }
        if party.seats.len() >= PARTY_MAX_PARTICIPANTS {
            return Err(PartyError::PartyFull);
        }
        party.seats.push(Seat {
            user_id: actor.user_id.clone(),
            display_name: actor.display_name.clone(),
            avatar_key: actor.avatar_key.clone(),
            ready: false,
            connections: 0,
            // Grace from join, cleared when the joiner's room SSE opens.
            away_since: Some(Instant::now()),
            last_entitlement_check: None,
        });
        let now = Instant::now();
        let view = Self::view(&party, now);
        Self::broadcast(&party, "party.updated", Self::updated_payload(&party, now));
        drop(party);
        Ok(view)
    }

    pub async fn set_ready(
        &self,
        actor: &PartyActor,
        party_id: &PartyId,
        ready: bool,
    ) -> Result<PartyView, PartyError> {
        let room = self.room(party_id).await?;
        let mut party = room.lock().await;
        let seat = party
            .seats
            .iter_mut()
            .find(|s| s.user_id == actor.user_id)
            .ok_or(PartyError::NotAParticipant)?;
        seat.ready = ready;
        let now = Instant::now();
        let view = Self::view(&party, now);
        Self::broadcast(&party, "party.updated", Self::updated_payload(&party, now));
        drop(party);
        Ok(view)
    }

    /// Leave the party. Removing the last seat tears the room down (and, if
    /// Live, ends the shared session) immediately — an explicit choice should
    /// release the transcode slot at once, not wait for the sweep.
    pub async fn leave(&self, actor: &PartyActor, party_id: &PartyId) -> Result<(), PartyError> {
        let room = self.room(party_id).await?;
        let empty = {
            let mut party = room.lock().await;
            let idx = party
                .seats
                .iter()
                .position(|s| s.user_id == actor.user_id)
                .ok_or(PartyError::NotAParticipant)?;
            party.seats.remove(idx);
            let now = Instant::now();
            Self::broadcast(&party, "party.updated", Self::updated_payload(&party, now));
            party.seats.is_empty()
        };
        if empty {
            self.teardown(party_id).await;
        }
        Ok(())
    }

    /// Start playback: bulk re-check every seat's durable access, mint the
    /// shared HLS session, flip Lobby → Live. Any participant may start; the
    /// starter becomes the technical owner.
    pub async fn start(
        &self,
        actor: &PartyActor,
        party_id: &PartyId,
        stream: &StreamService,
        playback: &PlaybackService,
        events: &EventBus,
    ) -> Result<PartyView, PartyError> {
        // Phase 1 (lock, no awaits): validate + snapshot the seats to check.
        let seats = {
            let room = self.room(party_id).await?;
            let party = room.lock().await;
            if party.state != PartyState::Lobby {
                return Err(PartyError::AlreadyStarted);
            }
            if !party.seats.iter().any(|s| s.user_id == actor.user_id) {
                return Err(PartyError::NotAParticipant);
            }
            party
                .seats
                .iter()
                .map(|s| (s.user_id.clone(), s.display_name.clone()))
                .collect::<Vec<_>>()
        };
        // Phase 2 (DB, no room lock): every seat's DURABLE access re-check —
        // grants/ratings may have changed since join. PIN overrides are
        // per-device and deliberately not modeled here: an override-lifted
        // member would need their own device's session anyway, and the
        // durable row is what the shared room can rely on.
        let item = {
            let room = self.room(party_id).await?;
            let party = room.lock().await;
            let item_id = party.item_id.clone();
            drop(party);
            media_item::find_by_id(&self.pool, item_id).await?
        };
        for (uid, name) in seats {
            // The ONE entitlement predicate, with the seat's display name
            // attached to its clean-denial verdict (gauntlet L1: `start` was
            // the one seat gate that re-implemented the rule inline — and by
            // wrapping EVERY error it also mislabeled a transient DB blip as
            // a lost seat). A transient problem now propagates as-is so the
            // starter can simply retry.
            match self.seat_still_entitled(&item, &uid).await {
                Ok(()) => {}
                Err(e) => {
                    tracing::debug!(party_id = %party_id, user_id = %uid, error = %e, "start blocked: participant lost access");
                    return Err(match e {
                        // Clean denials read as "this participant lost
                        // access": the grant/rating was revoked or the
                        // account is gone. A transient DB problem propagates
                        // as-is (never a misleading lost-access verdict —
                        // the starter simply retries).
                        PartyError::ParticipantLostAccess(_) | PartyError::ItemUnavailable(_) => {
                            PartyError::ParticipantLostAccess(name)
                        }
                        other => other,
                    });
                }
            }
        }
        // Phase 3+4 (ops + apply): serialized against teardown via the
        // session-op lock. Without it, a teardown racing between the mint
        // below and the re-lock would remove the room and orphan the freshly
        // minted session (a live transcode holding the slot, never ended).
        // A concurrent Start is handled by phase 4's state re-check as before.
        let op = {
            let room = self.room(party_id).await?;
            self.session_op(&room).await
        };
        let _guard = op.lock().await;
        // Re-check under the op lock (gauntlet H1): a teardown may have won
        // the lock while phase 2's DB checks ran and removed the room — once
        // we hold the op lock the room can no longer vanish, so this check
        // happens BEFORE the mint. Without it, a start that minted into a
        // just-removed room would orphan the session at phase 4 (nothing
        // would end the fresh transcode — it holds the slot until the idle
        // reaper and its party permit key is never pruned). Mirrors phase 1:
        // still Lobby + the starter still seated. A concurrent Start that
        // won while we waited shows as AlreadyStarted here, so no wasted
        // session is minted and ended.
        {
            let room = self.room(party_id).await?; // room gone → PartyNotFound, nothing minted
            let party = room.lock().await;
            if party.state != PartyState::Lobby {
                return Err(PartyError::AlreadyStarted);
            }
            if !party.seats.iter().any(|s| s.user_id == actor.user_id) {
                return Err(PartyError::NotAParticipant);
            }
        }
        // Phase 3 (ops, no room lock): mint under the starter's identity.
        let spec = MintSpec {
            item_id: item.id.clone(),
            party_id: party_id.clone(),
            owner: actor.user_id.clone(),
            owner_is_admin: actor.is_admin,
            owner_restriction: actor.restriction.clone(),
            // Start always mints at 0 — no duration is known yet, so the
            // end-runway cap (apply_mint) is a no-op here anyway.
            duration_seconds: 0.0,
        };
        let started = self
            .ops
            .start_playback_session(
                stream,
                playback,
                events,
                PlaybackRequest {
                    item_id: spec.item_id.clone(),
                    user_id: spec.owner.clone(),
                    is_admin: spec.owner_is_admin,
                    restriction: spec.owner_restriction.clone(),
                },
                spec.options(0.0),
            )
            .await
            .map_err(map_hls_err)?;
        // Phase 4 (re-lock): a concurrent Start may have won while we minted.
        let room = self.room(party_id).await?;
        let mut party = room.lock().await;
        if party.state != PartyState::Lobby {
            drop(party);
            let _ = self
                .ops
                .end_session(&started.info.session_id, &spec.owner, spec.owner_is_admin)
                .await;
            return Err(PartyError::AlreadyStarted);
        }
        let now = Instant::now();
        party.state = PartyState::Live;
        party.duration_seconds = started.duration_seconds;
        party.hls_owner = Some(spec.owner.clone());
        party.hls_owner_is_admin = spec.owner_is_admin;
        party.hls_owner_restriction = spec.owner_restriction.clone();
        party.mint_failures = 0;
        party.session = Some(PartySession {
            session_id: started.info.session_id.clone(),
            session_start_seconds: started.start_seconds,
            tier_names: started
                .info
                .tiers
                .iter()
                .map(|t| t.name.to_string())
                .collect(),
            playing: true,
            base_seconds: 0.0,
            base_timestamp: now,
            paused_by: None,
        });
        let view = Self::view(&party, now);
        Self::broadcast(
            &party,
            "party.live",
            json!({
                "event": "party.live",
                "transport": Self::transport_view(&party, now),
            }),
        );
        drop(party);
        Ok(view)
    }

    /// Transport control from any participant — last writer wins. Applied to
    /// the server timeline and broadcast; every client (including the actor)
    /// applies the authoritative echo. A seek outside the current session's
    /// window re-mints the shared session at the target.
    pub async fn control(
        &self,
        actor: &PartyActor,
        party_id: &PartyId,
        control: PartyControl,
        stream: &StreamService,
        playback: &PlaybackService,
        events: &EventBus,
    ) -> Result<(), PartyError> {
        // Phase 0 (no room lock across awaits): a participant's ONGOING access
        // is re-validated on every control — a grant/rating revoked mid-party
        // must not leave room powers in the hands of a member the serving
        // gate has cut off. The DURABLE-row rule (the same predicate
        // join/connect/sweep/start use — a PIN override lifts a session's own
        // viewing, not a shared room's ceiling) decides: a clean denial
        // rejects the control (eviction is the sweep's job), a transient DB
        // problem fails open so a blip can't freeze a live room. Only Live +
        // seated, so the fast path below keeps its own error precedence
        // (PartyEnded / NotAParticipant).
        {
            let room = self.room(party_id).await?;
            let (live, seated, item_id) = {
                let party = room.lock().await;
                (
                    party.state == PartyState::Live,
                    party.seats.iter().any(|s| s.user_id == actor.user_id),
                    party.item_id.clone(),
                )
            };
            if live && seated {
                let verdict = match media_item::find_by_id(&self.pool, item_id).await {
                    Ok(item) => self.seat_still_entitled(&item, &actor.user_id).await,
                    // The item row is gone = a clean denial; a DB blip at the
                    // read itself is transient — same fail-open leg as the
                    // gate queries below.
                    Err(e) => {
                        let err = PartyError::from(e);
                        if Self::entitlement_check_transient(&err) {
                            Ok(())
                        } else {
                            Err(err)
                        }
                    }
                };
                match verdict {
                    Ok(()) => {}
                    Err(e) if !Self::entitlement_check_transient(&e) => {
                        return Err(PartyError::ParticipantLostAccess(
                            actor.display_name.clone(),
                        ));
                    }
                    // Transient — the room stays controllable through a blip.
                    Err(_) => {}
                }
            }
        }
        // Locked fast path: play/pause and in-window seeks never await the
        // ops. Returns the seek target only when a re-mint is required.
        let remint: Option<f64> = {
            let room = self.room(party_id).await?;
            let mut party = room.lock().await;
            if party.state != PartyState::Live {
                return Err(PartyError::PartyEnded);
            }
            if !party.seats.iter().any(|s| s.user_id == actor.user_id) {
                return Err(PartyError::NotAParticipant);
            }
            let now = Instant::now();
            match control {
                PartyControl::Play => {
                    {
                        let session = party.session.as_mut().ok_or(PartyError::PartyEnded)?;
                        session.recompute_base(now);
                        session.playing = true;
                        session.paused_by = None;
                    }
                    Self::broadcast(
                        &party,
                        "party.transport",
                        Self::transport_payload(&party, now),
                    );
                    None
                }
                PartyControl::Pause => {
                    {
                        let session = party.session.as_mut().ok_or(PartyError::PartyEnded)?;
                        session.recompute_base(now);
                        session.playing = false;
                        session.paused_by = Some(actor.user_id.clone());
                    }
                    Self::broadcast(
                        &party,
                        "party.transport",
                        Self::transport_payload(&party, now),
                    );
                    None
                }
                PartyControl::Seek { position } => {
                    let (position_now, session_start) = {
                        let session = party.session.as_ref().ok_or(PartyError::PartyEnded)?;
                        (session.position_at(now), session.session_start_seconds)
                    };
                    let target = if party.duration_seconds > 0.0 {
                        position.clamp(0.0, party.duration_seconds)
                    } else {
                        position.max(0.0)
                    };
                    let in_window = target >= session_start - 1.0
                        && target <= position_now + PARTY_SEEK_LEAD_SECONDS;
                    if in_window {
                        {
                            let session = party.session.as_mut().ok_or(PartyError::PartyEnded)?;
                            session.recompute_base(now);
                            // A target in the window but BEFORE the session's
                            // start (the −1.0 tolerance spares a re-mint for
                            // near-window backward nudges) has no encoded
                            // content — clamp up to the window start so the
                            // applied anchor is always playable and the
                            // clients' media-time mapping never goes negative
                            // (gauntlet M6).
                            session.base_seconds = target.max(session_start);
                        }
                        Self::broadcast(
                            &party,
                            "party.transport",
                            Self::transport_payload(&party, now),
                        );
                        None
                    } else {
                        Some(target)
                    }
                }
            }
        };
        if let Some(target) = remint {
            // Serialize session replacement: a concurrent far-seek may have
            // re-anchored the window while this one waited, so re-evaluate
            // against the CURRENT session under the op lock instead of blindly
            // ending + minting over whatever is there now.
            let op = {
                let room = self.room(party_id).await?;
                self.session_op(&room).await
            };
            let _guard = op.lock().await;
            let decision = {
                let room = self.room(party_id).await?;
                let mut party = room.lock().await;
                if party.state != PartyState::Live {
                    return Err(PartyError::PartyEnded);
                }
                if !party.seats.iter().any(|s| s.user_id == actor.user_id) {
                    return Err(PartyError::NotAParticipant);
                }
                let now = Instant::now();
                let Some(session) = party.session.as_mut() else {
                    return Err(PartyError::PartyEnded);
                };
                let position_now = session.position_at(now);
                let in_window = target >= session.session_start_seconds - 1.0
                    && target <= position_now + PARTY_SEEK_LEAD_SECONDS;
                if in_window {
                    // The window moved under us (another re-mint won) — this
                    // seek is now a plain timeline update, not a re-mint.
                    session.recompute_base(now);
                    // Same clamp as the fast path: never anchor before the
                    // window's start (gauntlet M6).
                    session.base_seconds = target.max(session.session_start_seconds);
                    Self::broadcast(
                        &party,
                        "party.transport",
                        Self::transport_payload(&party, now),
                    );
                    None
                } else {
                    Some(session.session_id.clone())
                }
            };
            if let Some(old_session) = decision {
                // End the old session first (its slot would deadlock the new
                // mint), best-effort: an already-gone session is fine.
                let spec = self.mint_spec(party_id).await?;
                let _ = self
                    .ops
                    .end_session(&old_session, &spec.owner, spec.owner_is_admin)
                    .await;
                self.apply_mint(party_id, target, stream, playback, events)
                    .await?;
            }
        }
        Ok(())
    }

    /// A chat text message or reaction from any participant. Player-only
    /// surface: Live rooms only (the lobby has no chat), seated members.
    /// Throw-away by design — messages live in the room's ring buffer, ride
    /// the room channel as `party.chat` events, and die with the party (the
    /// in-memory posture of the room itself). Deliberately NOT the session-op
    /// path: the room lock is the whole critical section (lock → validate +
    /// stamp + append + broadcast, no await — the control fast path's
    /// discipline), and there is no per-message entitlement DB probe — chat
    /// is low-stakes and cooldown-throttled, and a revoked member is already
    /// cut at the connect/sweep boundaries within the disconnect grace.
    pub async fn send_chat(
        &self,
        actor: &PartyActor,
        party_id: &PartyId,
        kind: PartyChatKind,
        body: String,
    ) -> Result<(), PartyError> {
        // Validation is pure — fail fast before the lock. Control characters
        // are stripped (the input is single-line; the client never sends
        // them, but the wire is not the client) — and so are the Unicode
        // bidi override/isolate controls (Cf, missed by `is_control`), which
        // could visually reorder a message inside its `dir="auto"` bubble
        // (gauntlet L4). Legitimate Cf joiners (emoji/scripts) are kept.
        let body: String = body
            .trim()
            .chars()
            .filter(|c| !c.is_control() && !is_bidi_override(*c))
            .collect();
        if body.is_empty() {
            return Err(PartyError::ChatEmpty);
        }
        if body.chars().count() > PARTY_CHAT_MAX_LEN {
            return Err(PartyError::ChatTooLong);
        }
        if kind == PartyChatKind::Reaction && !PARTY_CHAT_REACTION_EMOJIS.contains(&body.as_str()) {
            return Err(PartyError::InvalidReaction);
        }
        let room = self.room(party_id).await?;
        let mut party = room.lock().await;
        if party.state != PartyState::Live {
            return Err(PartyError::PartyEnded);
        }
        let seat = party
            .seats
            .iter()
            .find(|s| s.user_id == actor.user_id)
            .ok_or(PartyError::NotAParticipant)?;
        // Per-member anti-flood clock (one field; the required gap is
        // kind-specific). Reactions are throttled harder — a burst is capped
        // visually client-side, and the channel stays quiet.
        let cooldown = match kind {
            PartyChatKind::Text => PARTY_CHAT_TEXT_COOLDOWN,
            PartyChatKind::Reaction => PARTY_CHAT_REACTION_COOLDOWN,
        };
        let now = Instant::now();
        if let Some(last) = party.chat_cooldowns.get(&actor.user_id) {
            if now.duration_since(*last) < cooldown {
                return Err(PartyError::ChatThrottled);
            }
        }
        let message = PartyChatMessage {
            id: party.chat_seq,
            kind,
            user_id: actor.user_id.clone(),
            display_name: seat.display_name.clone(),
            avatar_key: seat.avatar_key.clone(),
            body,
        };
        party.chat_seq += 1;
        party.chat_cooldowns.insert(actor.user_id.clone(), now);
        party.chat.push_back(message.clone());
        if party.chat.len() > PARTY_CHAT_RING_CAPACITY {
            party.chat.pop_front();
        }
        Self::broadcast(&party, "party.chat", Self::chat_payload(&message));
        Ok(())
    }

    /// A party-SSE connection established for a seated user — the seat's
    /// reconnect signal (plan §7.6). Returns `false` (route 404s) when the
    /// user has no seat, the room is gone, or their ongoing access lapsed — a
    /// revoked member must not be able to re-arm their seat's liveness.
    pub async fn note_connect(&self, party_id: &PartyId, user_id: &UserId) -> bool {
        // Snapshot under the lock (never await the DB with the room locked):
        // seat presence and the party item the ongoing-access check needs.
        let (seated, item_id) = {
            let Ok(room) = self.room(party_id).await else {
                return false;
            };
            let party = room.lock().await;
            (
                party.seats.iter().any(|s| &s.user_id == user_id),
                party.item_id.clone(),
            )
        };
        if !seated {
            return false;
        }
        // Ongoing-access gate (gauntlet M1): a clean denial evicts the seat
        // (the client's error-path refetch then surfaces the eviction); a
        // transient DB problem fails open — the connection is the seat's
        // liveness signal and must not die because the database blinked.
        let entitled = match media_item::find_by_id(&self.pool, item_id).await {
            Ok(item) => match self.seat_still_entitled(&item, user_id).await {
                Ok(()) => true,
                // Fail open ONLY on a transient DB problem; a clean denial
                // (revoked grant / restricted item) refuses the connect.
                Err(e) => Self::entitlement_check_transient(&e),
            },
            Err(e) => Self::entitlement_check_transient(&PartyError::from(e)),
        };
        if !entitled {
            self.drop_seat(party_id, user_id).await;
            return false;
        }
        let Ok(room) = self.room(party_id).await else {
            return false;
        };
        let mut party = room.lock().await;
        let Some(seat) = party.seats.iter_mut().find(|s| &s.user_id == user_id) else {
            return false;
        };
        if seat.connections >= PARTY_MAX_CONNECTIONS_PER_SEAT {
            // Per-seat connection bound (gauntlet M3): a member's room events
            // are fanned out once per open connection, so an unbounded
            // open-connection loop multiplies every broadcast for everyone.
            // Legit multi-tab/multi-device viewing is a handful — beyond the
            // cap is a broken client; refuse (the route 404s) rather than
            // re-arm the seat for each excess connection.
            return false;
        }
        let was_connected = seat.connected();
        seat.connections = seat.connections.saturating_add(1);
        let now = Instant::now();
        seat.away_since = None;
        // The connect-time check is a full re-validation — sync the sweep's
        // throttle clock so a just-reconnected seat isn't probed next tick.
        seat.last_entitlement_check = Some(now);
        if !was_connected {
            Self::broadcast(&party, "party.updated", Self::updated_payload(&party, now));
        }
        true
    }

    /// A party-SSE connection ended — decrement the seat's counter; the grace
    /// clock starts when it reaches zero. No-op when the seat/room is gone.
    pub async fn note_disconnect(&self, party_id: &PartyId, user_id: &UserId) {
        let Ok(room) = self.room(party_id).await else {
            return;
        };
        let mut party = room.lock().await;
        let Some(seat) = party.seats.iter_mut().find(|s| &s.user_id == user_id) else {
            return;
        };
        let was_connected = seat.connected();
        seat.connections = seat.connections.saturating_sub(1);
        let now = Instant::now();
        if seat.connections == 0 {
            seat.away_since = Some(now);
        }
        if was_connected && !seat.connected() {
            Self::broadcast(&party, "party.updated", Self::updated_payload(&party, now));
        }
    }

    /// Subscribe to a room's broadcast channel — the per-party SSE route
    /// subscribes AFTER the membership connect, so a receiver is always a
    /// current participant. `None` when the room is gone.
    pub async fn room_receiver(
        &self,
        party_id: &PartyId,
    ) -> Option<broadcast::Receiver<(String, String)>> {
        let room = self.room(party_id).await.ok()?;
        let party = room.lock().await;
        Some(party.tx.subscribe())
    }

    /// Background sweep (the binary spawns a `tokio::time::interval` loop that
    /// calls this): evict seats past the disconnect grace, evict CONNECTED
    /// seats whose ongoing access lapsed, tear down empty rooms, and recover a
    /// Live room's crashed shared session (re-mint; a completed session is a
    /// NORMAL state under 1S — the room stays alive until the seats empty).
    /// `now` is injectable for tests.
    pub async fn sweep_tick(
        &self,
        now: Instant,
        stream: &StreamService,
        playback: &PlaybackService,
        events: &EventBus,
    ) {
        for id in self.room_ids().await {
            // Seat grace + empty-room teardown.
            let room = match self.room(&id).await {
                Ok(room) => room,
                Err(_) => continue,
            };
            let empty = {
                let mut party = room.lock().await;
                let mut removed = Vec::new();
                party.seats.retain(|s| {
                    let keep = s.connections > 0
                        || s.away_since
                            .map(|t| now.duration_since(t) <= PARTY_SEAT_DISCONNECT_GRACE)
                            .unwrap_or(true);
                    if !keep {
                        removed.push(s.user_id.clone());
                    }
                    keep
                });
                let evicted = removed.len();
                for uid in &removed {
                    party.chat_cooldowns.remove(uid);
                }
                if evicted > 0 {
                    Self::broadcast(&party, "party.updated", Self::updated_payload(&party, now));
                }
                party.seats.is_empty()
            };
            if empty {
                self.teardown(&id).await;
                continue;
            }
            // Ongoing-access pass (gauntlet M1): evict CONNECTED seats whose
            // library grant/rating was revoked mid-party — a revoked member
            // must not keep room powers (control) or an SSE seat. The HLS
            // serving gate only re-checks grants while they keep requesting
            // segments, so the sweep is the room's own cut. Throttled per
            // seat; disconnected seats are the grace pass's job, and the
            // connect gate re-validates on every (re)connect.
            let stale: Vec<UserId> = {
                let party = room.lock().await;
                party
                    .seats
                    .iter()
                    .filter(|s| s.connections > 0)
                    .filter(|s| {
                        s.last_entitlement_check
                            .map(|t| now.duration_since(t) > PARTY_ENTITLEMENT_RECHECK)
                            .unwrap_or(true)
                    })
                    .map(|s| s.user_id.clone())
                    .collect()
            };
            if !stale.is_empty() {
                let item_id = {
                    let party = room.lock().await;
                    party.item_id.clone()
                };
                let item = media_item::find_by_id(&self.pool, item_id).await.ok();
                // An unloadable item (DB blip, row gone) skips the pass — a
                // DB blip must not mass-evict a room, and a vanished item is
                // already handled by the session-health path below.
                if let Some(item) = item {
                    let mut lapsed = Vec::new();
                    let mut entitled = Vec::new();
                    for uid in &stale {
                        match self.seat_still_entitled(&item, uid).await {
                            Ok(()) => entitled.push(uid.clone()),
                            // Clean denial → evict. A transient DB problem
                            // leaves the clock untouched (only `entitled`
                            // seats are stamped below) so the next sweep
                            // re-probes — a blip must not defer a revocation
                            // by a full window.
                            Err(e) if !Self::entitlement_check_transient(&e) => {
                                lapsed.push(uid.clone());
                            }
                            Err(_) => {}
                        }
                    }
                    let empty = {
                        let mut party = room.lock().await;
                        let mut removed = Vec::new();
                        party.seats.retain(|s| {
                            let keep = !lapsed.contains(&s.user_id);
                            if !keep {
                                removed.push(s.user_id.clone());
                            }
                            keep
                        });
                        let evicted = removed.len();
                        for uid in &removed {
                            party.chat_cooldowns.remove(uid);
                        }
                        for seat in party.seats.iter_mut() {
                            if seat.connections > 0 && entitled.contains(&seat.user_id) {
                                seat.last_entitlement_check = Some(now);
                            }
                        }
                        if evicted > 0 {
                            Self::broadcast(
                                &party,
                                "party.updated",
                                Self::updated_payload(&party, now),
                            );
                        }
                        party.seats.is_empty()
                    };
                    if empty {
                        self.teardown(&id).await;
                        continue;
                    }
                }
            }
            // Session health for Live rooms with seats remaining.
            let health = {
                let party = room.lock().await;
                if party.state != PartyState::Live {
                    None
                } else {
                    party.session.as_ref().map(|s| s.session_id.clone())
                }
            };
            let Some(session_id) = health else { continue };
            match self.ops.session_completed(&session_id).await {
                // End of item: the transcode finished, but the party is NOT
                // over (MAR-049 1S — the party ends by presence, never by
                // encoder exit). Members keep control (pause/resume/seek
                // together) through the completed tail, served from disk, and
                // each client's media `ended` fires normally into its own
                // NextUp. The room dissolves only when the seats empty (the
                // grace pass above → teardown) or the re-mint ceiling below.
                Some(_) => {}
                // Session gone (crash/admin kill/cleanup race) → re-mint at
                // the current timeline position, bounded.
                None => {
                    self.recover_session(&room, &id, now, stream, playback, events)
                        .await
                }
            }
        }
    }

    /// Recover a Live room whose shared session crashed: re-mint at the
    /// current timeline position, bounded by [`PARTY_MINT_RETRY_CEILING`]. The
    /// transport state (playing / paused_by — a paused party must recover
    /// PAUSED, never silently playing) is preserved by the apply-time read in
    /// [`Self::apply_mint`], which also makes a control landing mid-mint the
    /// last writer. Serialized with every other session replacement via the
    /// session-op lock; re-checks the CURRENT session after acquiring it,
    /// because a control-driven re-mint may have healed the crash while this
    /// sweep waited.
    async fn recover_session(
        &self,
        room: &Arc<Mutex<Party>>,
        party_id: &PartyId,
        now: Instant,
        stream: &StreamService,
        playback: &PlaybackService,
        events: &EventBus,
    ) {
        let op = self.session_op(room).await;
        let _guard = op.lock().await;
        // Re-read under the lock: the session may have been replaced (a
        // remint that completed while we waited for the op) or the room may
        // no longer be Live.
        let snapshot = {
            let party = room.lock().await;
            if party.state != PartyState::Live {
                return;
            }
            party
                .session
                .as_ref()
                .map(|s| (s.session_id.clone(), s.position_at(now)))
        };
        let Some((session_id, position)) = snapshot else {
            return; // nothing to recover (never minted — not Live with a session)
        };
        // Healed while we waited? A live session for this id means another
        // flow re-minted already — skip (its broadcast re-anchored everyone).
        if self.ops.session_completed(&session_id).await.is_some() {
            return;
        }
        // Attempt the re-mint at the current position. Only a GENUINE failure
        // consumes the retry ceiling: `Busy` means the single transcode slot
        // is held by another stream — it resolves by itself and needs no
        // anchor change, so a room whose crash landed in a busy window must
        // survive and retry on the next sweep (gauntlet M5). Success resets
        // the counter inside `apply_mint`.
        if let Err(e) = self
            .apply_mint(party_id, position, stream, playback, events)
            .await
        {
            if matches!(e, PartyError::Busy) {
                tracing::debug!(party_id = %party_id, "party session re-mint deferred: transcode slot held");
                return;
            }
            tracing::warn!(party_id = %party_id, error = %e, "party session re-mint failed");
            let attempts = {
                let mut party = room.lock().await;
                party.mint_failures += 1;
                party.mint_failures
            };
            if attempts > PARTY_MINT_RETRY_CEILING {
                let party = room.lock().await;
                Self::broadcast(&party, "party.ended", Self::ended_payload("stream_failed"));
                drop(party);
                // Room-end path: release the party-keyed transcode permit (the
                // op lock is already held here — no re-mint can re-acquire it).
                self.ops.prune_party_permit(party_id).await;
                self.remove(party_id).await;
            }
        }
    }

    /// 1 Hz transport heartbeat for Live, playing parties (the binary spawns
    /// the loop). Paused parties are static — transitions already re-anchored
    /// everyone — so they are skipped to keep the channel quiet.
    pub async fn heartbeat_tick(&self, now: Instant) {
        for id in self.room_ids().await {
            let Ok(room) = self.room(&id).await else {
                continue;
            };
            let party = room.lock().await;
            if party.state != PartyState::Live {
                continue;
            }
            if party.session.as_ref().is_some_and(|s| s.playing) {
                Self::broadcast(
                    &party,
                    "party.transport",
                    Self::transport_payload(&party, now),
                );
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::user_library;
    use crate::test_support;
    use crate::write_actor::WriteActorHandle;
    use std::collections::HashSet;
    use std::sync::Mutex as StdMutex;

    // -- Fake session ops ------------------------------------------------------

    #[derive(Debug, Clone, PartialEq)]
    enum OpsCall {
        Start {
            owner: UserId,
            start_seconds: f64,
            client_id: Option<String>,
            party_id: Option<PartyId>,
            permit_key: Option<String>,
        },
        End {
            session_id: String,
        },
        Prune {
            party_id: PartyId,
        },
    }

    /// Records every ops call and simulates the HLS session registry: a
    /// session is "live" until ended; `session_completed` answers for live
    /// sessions with the configured flag and `None` for ended/unknown ones.
    #[derive(Clone)]
    struct FakeOps {
        calls: Arc<StdMutex<Vec<OpsCall>>>,
        live: Arc<StdMutex<HashSet<String>>>,
        /// The completion answer for a LIVE session (end-of-item simulation).
        completed: Arc<StdMutex<bool>>,
        /// Successful starts left before `start_playback_session` fails.
        starts_allowed: Arc<StdMutex<usize>>,
        /// The failure returned once `starts_allowed` is exhausted: `false`
        /// (default) fails with Busy — the fake's model of a held slot;
        /// `true` fails with NoPlayableContent, a GENUINE encoder failure —
        /// the class the retry ceiling exists for (gauntlet M5: Busy is
        /// deferred, never ceiling-consuming).
        fail_hard: Arc<StdMutex<bool>>,
        /// Yield inside every mint for this long — lets two concurrent
        /// re-mints deterministically overlap in the serialization tests.
        mint_delay: Option<Duration>,
    }

    impl Default for FakeOps {
        fn default() -> Self {
            Self {
                calls: Arc::new(StdMutex::new(Vec::new())),
                live: Arc::new(StdMutex::new(HashSet::new())),
                completed: Arc::new(StdMutex::new(false)),
                starts_allowed: Arc::new(StdMutex::new(usize::MAX)),
                fail_hard: Arc::new(StdMutex::new(false)),
                mint_delay: None,
            }
        }
    }

    impl PartySessionOps for FakeOps {
        fn start_playback_session<'a>(
            &'a self,
            _stream: &'a StreamService,
            _playback: &'a PlaybackService,
            _events: &'a EventBus,
            request: PlaybackRequest,
            options: HlsSessionOptions,
        ) -> BoxFuture<'a, Result<StartedHlsSession, HlsServiceError>> {
            let session_id = format!("s{}", self.calls.lock().unwrap().len() + 1);
            Box::pin(async move {
                let delay = self.mint_delay;
                if let Some(delay) = delay {
                    // Yield mid-mint so a second concurrent re-mint can
                    // overlap the first (the serialization tests depend on
                    // this interleaving being reachable).
                    tokio::time::sleep(delay).await;
                }
                let mut allowed = self.starts_allowed.lock().unwrap();
                if *allowed == 0 {
                    return Err(if *self.fail_hard.lock().unwrap() {
                        HlsServiceError::NoPlayableContent
                    } else {
                        HlsServiceError::Busy
                    });
                }
                *allowed -= 1;
                drop(allowed);
                self.calls.lock().unwrap().push(OpsCall::Start {
                    owner: request.user_id,
                    start_seconds: options.start_seconds,
                    client_id: options.client_id.clone(),
                    party_id: options.party_id.clone(),
                    permit_key: options.per_user_permit_key.clone(),
                });
                self.live.lock().unwrap().insert(session_id.clone());
                Ok(StartedHlsSession {
                    info: crate::services::hls::HlsSessionInfo {
                        session_id,
                        session_dir: PathBuf::from("/tmp/party-test"),
                        master_playlist_path: PathBuf::from("/tmp/party-test/master.m3u8"),
                        tiers: vec![],
                    },
                    start_seconds: options.start_seconds,
                    duration_seconds: 7_200.0,
                })
            })
        }

        fn end_session<'a>(
            &'a self,
            session_id: &'a str,
            _user_id: &'a UserId,
            _is_admin: bool,
        ) -> BoxFuture<'a, Result<(), HlsServiceError>> {
            Box::pin(async move {
                self.live.lock().unwrap().remove(session_id);
                self.calls.lock().unwrap().push(OpsCall::End {
                    session_id: session_id.to_owned(),
                });
                Ok(())
            })
        }

        fn session_completed<'a>(&'a self, session_id: &'a str) -> BoxFuture<'a, Option<bool>> {
            let answer = *self.completed.lock().unwrap();
            Box::pin(async move {
                if self.live.lock().unwrap().contains(session_id) {
                    Some(answer)
                } else {
                    None
                }
            })
        }

        fn prune_party_permit<'a>(&'a self, party_id: &'a PartyId) -> BoxFuture<'a, ()> {
            Box::pin(async move {
                self.calls.lock().unwrap().push(OpsCall::Prune {
                    party_id: party_id.clone(),
                });
            })
        }
    }

    // -- Fixtures -----------------------------------------------------------------

    struct Ctx {
        handle: WriteActorHandle,
        registry: PartyRegistry,
        stream: StreamService,
        playback: PlaybackService,
        events: EventBus,
        _db: test_support::TestDb,
    }

    async fn ctx() -> Ctx {
        let db = test_support::test_db().await;
        Ctx {
            handle: db.handle.clone(),
            registry: PartyRegistry::default(),
            stream: StreamService::new(db.pool.clone()),
            playback: PlaybackService::new(db.pool.clone()),
            events: EventBus::new(),
            _db: db,
        }
    }

    impl Ctx {
        fn service(&self, ops: FakeOps) -> PartyService {
            PartyService::new(self.stream.pool(), self.registry.clone()).with_session_ops(ops)
        }
        fn actor(&self, user: &crate::models::user::User) -> PartyActor {
            PartyActor {
                user_id: user.id.clone(),
                is_admin: user.is_admin,
                display_name: user
                    .display_name
                    .clone()
                    .unwrap_or_else(|| user.username.clone()),
                avatar_key: None,
                restriction: None,
            }
        }
    }

    async fn seed_item(ctx: &Ctx, path: &str) -> (crate::models::library::Library, ItemId) {
        let lib = test_support::seed_library(
            &ctx.handle,
            "PartyLib",
            crate::models::library::LibraryType::Movie,
            "",
        )
        .await;
        let item = test_support::seed_media_item(&ctx.handle, &lib.id, path).await;
        (lib, item.id)
    }

    fn admin_actor(uid: &UserId) -> PartyActor {
        PartyActor {
            user_id: uid.clone(),
            is_admin: true,
            display_name: "Admin".into(),
            avatar_key: None,
            restriction: None,
        }
    }

    async fn subscribe(ctx: &Ctx, party_id: &PartyId) -> broadcast::Receiver<(String, String)> {
        // Clone the sender out of the locked room so the returned receiver
        // outlives both guards.
        let tx = ctx
            .registry
            .rooms
            .read()
            .await
            .get(party_id)
            .unwrap()
            .lock()
            .await
            .tx
            .clone();
        tx.subscribe()
    }

    // -- Tests ----------------------------------------------------------------------

    #[test]
    fn position_advances_only_while_playing() {
        let t0 = Instant::now();
        let mut session = PartySession {
            session_id: "s".into(),
            session_start_seconds: 0.0,
            tier_names: vec![],
            playing: true,
            base_seconds: 10.0,
            base_timestamp: t0,
            paused_by: None,
        };
        let later = t0 + Duration::from_secs(5);
        assert!((session.position_at(later) - 15.0).abs() < 0.01);
        session.recompute_base(later);
        session.playing = false;
        let much_later = later + Duration::from_secs(60);
        assert!((session.position_at(much_later) - 15.0).abs() < 0.01);
        // Freeze the paused position as the new base, THEN resume playback.
        session.recompute_base(much_later);
        session.playing = true;
        let end = much_later + Duration::from_secs(2);
        assert!((session.position_at(end) - 17.0).abs() < 0.01);
    }

    #[tokio::test]
    async fn create_requires_visibility_and_rejects_music_tracks() {
        let ctx = ctx().await;
        let admin = test_support::seed_user(&ctx.handle, "admin", true).await;
        let standard = test_support::seed_user(&ctx.handle, "kid", false).await;
        let (lib, item) = seed_item(&ctx, "/movies/a.mkv").await;

        let svc = ctx.service(FakeOps::default());

        // Admin sees it.
        let view = svc
            .create(&admin_actor(&admin.id), item.clone())
            .await
            .expect("admin create");
        assert_eq!(view.state, PartyState::Lobby);
        assert_eq!(view.seats.len(), 1);
        assert_eq!(view.seats[0].user_id, admin.id);

        // A standard user without the library grant gets a 404-class error.
        let err = svc
            .create(&ctx.actor(&standard), item.clone())
            .await
            .unwrap_err();
        assert!(matches!(err, PartyError::ItemUnavailable(_)), "got {err:?}");

        // ... but not after a grant.
        crate::models::user_library::grant(&ctx.handle, standard.id.clone(), lib.id.clone())
            .await
            .expect("grant");
        svc.create(&ctx.actor(&standard), item.clone())
            .await
            .expect("granted create");

        // A music track (album-linked) is rejected.
        let album = test_support::seed_album(&ctx.handle, "Party Album").await;
        let track = test_support::seed_media_item_with(
            &ctx.handle,
            &lib.id,
            "/music/track.flac",
            test_support::SeedMediaItemOptions {
                album_id: Some(album.id),
                track_number: Some(1),
                ..Default::default()
            },
        )
        .await;
        let err = svc
            .create(&admin_actor(&admin.id), track.id)
            .await
            .unwrap_err();
        assert!(matches!(err, PartyError::InvalidItemKind), "got {err:?}");
    }

    #[tokio::test]
    async fn create_tv_party_labels_the_episode_with_show_and_season() {
        // The party's lobby/discovery label must carry the SHOW + season for a
        // TV episode (`Example Title (S1E1): Tape 1, Side A`) — never a bare
        // episode title, which left the nav list / lobby / player without any
        // show or season context.
        let ctx = ctx().await;
        let admin = test_support::seed_user(&ctx.handle, "admin", true).await;
        let lib = test_support::seed_library(
            &ctx.handle,
            "TV",
            crate::models::library::LibraryType::Tv,
            "",
        )
        .await;
        let show = test_support::seed_tv_show(&ctx.handle, &lib.id, "Example Title", None).await;
        let season = test_support::seed_tv_season(&ctx.handle, &show.id, 1).await;
        let episode = test_support::seed_media_item_with(
            &ctx.handle,
            &lib.id,
            "/tv/example_title/S01E01.mkv",
            test_support::SeedMediaItemOptions {
                season_id: Some(season.id.clone()),
                episode_number: Some(1),
                ..Default::default()
            },
        )
        .await;
        test_support::seed_media_metadata(&ctx.handle, &episode.id, "Tape 1, Side A").await;

        let svc = ctx.service(FakeOps::default());
        let view = svc
            .create(&admin_actor(&admin.id), episode.id)
            .await
            .expect("create");
        assert_eq!(view.item_title, "Example Title (S1E1): Tape 1, Side A");

        // The discovery summary carries the same composed label.
        let summaries = svc.list(&admin_actor(&admin.id)).await;
        assert_eq!(
            summaries[0].item_title,
            "Example Title (S1E1): Tape 1, Side A"
        );
    }

    #[tokio::test]
    async fn create_for_the_same_item_returns_the_existing_room() {
        // MAR-049: two people agreeing to watch the same movie at the same
        // time must end up in ONE room. A second create for the same item
        // returns the first room (the second creator lands in its lobby as a
        // non-member and joins) — never a duplicate room racing the first.
        let ctx = ctx().await;
        let alice = test_support::seed_user(&ctx.handle, "alice", true).await;
        let mom = test_support::seed_user(&ctx.handle, "mom", true).await;
        let (_lib, item) = seed_item(&ctx, "/movies/same.mkv").await;

        let svc = ctx.service(FakeOps::default());
        let first = svc
            .create(&admin_actor(&alice.id), item.clone())
            .await
            .unwrap();
        let second = svc.create(&admin_actor(&mom.id), item).await.unwrap();

        assert_eq!(first.id, second.id, "one room per item");
        assert!(
            ctx.registry.rooms.read().await.len() == 1,
            "no duplicate room was created"
        );
        // The second creator is NOT auto-seated — the lobby shows them the
        // Join affordance (create ≠ join).
        assert!(
            second.seats.iter().all(|s| s.user_id != mom.id),
            "the returning creator is a non-member"
        );
    }

    #[tokio::test]
    async fn create_and_teardown_publish_presence_events() {
        // MAR-049 presence: room creation and every room removal publish
        // `party.created` / `party.ended` on the global fan-out channel
        // (non-member discovery — nav indicator, item-page join affordance).
        // The payload is presence-only: party id / item id / state.
        let ctx = ctx().await;
        let alice = test_support::seed_user(&ctx.handle, "alice", true).await;
        let (_lib, item) = seed_item(&ctx, "/movies/presence.mkv").await;

        let (tx, mut rx) = broadcast::channel(16);
        let svc = ctx.service(FakeOps::default()).with_presence_events(tx);
        let party = svc.create(&admin_actor(&alice.id), item).await.unwrap();

        let (name, data) = rx.recv().await.unwrap();
        assert_eq!(name, "party.created");
        let json: Value = serde_json::from_str(&data).unwrap();
        assert_eq!(json["party_id"], party.id.to_string());
        assert_eq!(json["state"], "lobby");

        // The creator leaving an empty room tears it down — the removal
        // publishes the matching ended event.
        svc.leave(&admin_actor(&alice.id), &party.id)
            .await
            .expect("leave");
        let (name, data) = rx.recv().await.unwrap();
        assert_eq!(name, "party.ended");
        let json: Value = serde_json::from_str(&data).unwrap();
        assert_eq!(json["party_id"], party.id.to_string());
        assert_eq!(json["state"], "lobby");
    }

    #[tokio::test]
    async fn registry_room_exists_tracks_room_lifecycle() {
        // The HLS session task's idle arm consults `room_exists` before
        // reaping a party-owned session: the room's presence supersedes the
        // idle watchdog for the session's whole life (MAR-049 1S).
        let ctx = ctx().await;
        let alice = test_support::seed_user(&ctx.handle, "alice", true).await;
        let (_lib, item) = seed_item(&ctx, "/movies/exists.mkv").await;

        let svc = ctx.service(FakeOps::default());
        let party = svc.create(&admin_actor(&alice.id), item).await.unwrap();
        assert!(
            ctx.registry.room_exists(&party.id).await,
            "room exists after create"
        );
        assert!(
            !ctx.registry.room_exists(&PartyId::new()).await,
            "unknown room does not exist"
        );
        svc.leave(&admin_actor(&alice.id), &party.id)
            .await
            .expect("leave");
        assert!(
            !ctx.registry.room_exists(&party.id).await,
            "room gone after the last member leaves"
        );
    }

    #[tokio::test]
    async fn summary_seat_count_counts_connected_watchers_only() {
        // MAR-049: "N watching" on the discovery surfaces (nav indicator,
        // item-page join affordance) counts CONNECTED seats — people whose
        // player (or pre-live lobby) room SSE is open. A seat that is merely
        // registered (away within its grace, or a member parked on a live
        // room's lobby with no SSE) must not inflate the number.
        let ctx = ctx().await;
        let alice = test_support::seed_user(&ctx.handle, "alice", true).await;
        let mom = test_support::seed_user(&ctx.handle, "mom", true).await;
        let (_lib, item) = seed_item(&ctx, "/movies/count.mkv").await;

        let svc = ctx.service(FakeOps::default());
        let party = svc.create(&admin_actor(&alice.id), item).await.unwrap();
        let party_id = party.id.clone();
        svc.join(&admin_actor(&mom.id), &party_id)
            .await
            .expect("join mom");

        // No SSE connections yet (fresh create/join): zero watching.
        let summaries = svc.list(&admin_actor(&alice.id)).await;
        let s = summaries.iter().find(|s| s.id == party_id).unwrap();
        assert_eq!(s.seat_count, 0, "no connected seat, no watcher");

        // Alice's lobby SSE opens → 1 watching; Mom's too → 2.
        assert!(svc.note_connect(&party_id, &alice.id).await);
        let summaries = svc.list(&admin_actor(&alice.id)).await;
        let s = summaries.iter().find(|s| s.id == party_id).unwrap();
        assert_eq!(s.seat_count, 1);
        assert!(svc.note_connect(&party_id, &mom.id).await);
        let summaries = svc.list(&admin_actor(&alice.id)).await;
        let s = summaries.iter().find(|s| s.id == party_id).unwrap();
        assert_eq!(s.seat_count, 2);

        // Mom leaves the player (SSE closed, grace ticking): back to 1 — the
        // seat still EXISTS (it will be swept after the grace) but is not
        // watching.
        svc.note_disconnect(&party_id, &mom.id).await;
        let summaries = svc.list(&admin_actor(&alice.id)).await;
        let s = summaries.iter().find(|s| s.id == party_id).unwrap();
        assert_eq!(s.seat_count, 1, "away seat is not a watcher");
        assert!(
            ctx.registry.contains_participant(&party_id, &mom.id).await,
            "the away seat still exists within its grace"
        );
    }

    #[tokio::test]
    async fn join_seat_taken_and_ready_flow() {
        let ctx = ctx().await;
        let alice = test_support::seed_user(&ctx.handle, "alice", true).await;
        let mom = test_support::seed_user(&ctx.handle, "mom", true).await;
        let (_lib, item) = seed_item(&ctx, "/movies/b.mkv").await;

        let svc = ctx.service(FakeOps::default());
        let party = svc.create(&admin_actor(&alice.id), item).await.unwrap();
        let party_id = party.id;

        let joined = svc
            .join(&admin_actor(&mom.id), &party_id)
            .await
            .expect("join");
        assert_eq!(joined.seats.len(), 2);

        // Duplicate seat for the same user is rejected.
        let err = svc
            .join(&admin_actor(&mom.id), &party_id)
            .await
            .unwrap_err();
        assert!(matches!(err, PartyError::SeatTaken), "got {err:?}");

        let updated = svc
            .set_ready(&admin_actor(&mom.id), &party_id, true)
            .await
            .unwrap();
        let mom_seat = updated.seats.iter().find(|s| s.user_id == mom.id).unwrap();
        assert!(mom_seat.ready);
        assert!(!mom_seat.connected);

        // A stranger cannot ready or leave.
        let stranger = test_support::seed_user(&ctx.handle, "stranger", true).await;
        let err = svc
            .set_ready(&admin_actor(&stranger.id), &party_id, true)
            .await
            .unwrap_err();
        assert!(matches!(err, PartyError::NotAParticipant));
    }

    #[tokio::test]
    async fn start_mints_party_session_and_second_start_is_rejected() {
        let ctx = ctx().await;
        let alice = test_support::seed_user(&ctx.handle, "alice", true).await;
        let mom = test_support::seed_user(&ctx.handle, "mom", true).await;
        let (_lib, item) = seed_item(&ctx, "/movies/c.mkv").await;

        let ops = FakeOps::default();
        let svc = ctx.service(ops.clone());
        let party = svc.create(&admin_actor(&alice.id), item).await.unwrap();
        let party_id = party.id;
        svc.join(&admin_actor(&mom.id), &party_id).await.unwrap();

        let live = svc
            .start(
                &admin_actor(&alice.id),
                &party_id,
                &ctx.stream,
                &ctx.playback,
                &ctx.events,
            )
            .await
            .expect("start");
        assert_eq!(live.state, PartyState::Live);
        let transport = live.transport.expect("transport");
        let session = transport.session.expect("session");
        assert!(transport.playing);
        assert_eq!(session.session_start_seconds, 0.0);

        // Mint options carry the party scoping (client id, party id, permit
        // key all keyed to the party, never the starter's user id).
        {
            let calls = ops.calls.lock().unwrap();
            let OpsCall::Start {
                owner,
                client_id,
                party_id: pid,
                permit_key,
                ..
            } = &calls[0]
            else {
                panic!("expected start call");
            };
            let party_key = format!("party:{party_id}");
            assert!(owner == &alice.id);
            assert_eq!(client_id.as_deref(), Some(party_key.as_str()));
            assert_eq!(pid.as_ref(), Some(&party_id));
            assert_eq!(permit_key.as_deref(), Some(party_key.as_str()));
        }

        let err = svc
            .start(
                &admin_actor(&mom.id),
                &party_id,
                &ctx.stream,
                &ctx.playback,
                &ctx.events,
            )
            .await
            .unwrap_err();
        assert!(matches!(err, PartyError::AlreadyStarted));
    }

    #[tokio::test]
    async fn start_fails_when_a_participant_lost_access() {
        let ctx = ctx().await;
        let admin = test_support::seed_user(&ctx.handle, "admin", true).await;
        let kid = test_support::seed_user(&ctx.handle, "kid", false).await;
        let (lib, item) = seed_item(&ctx, "/movies/d.mkv").await;
        user_library::grant(&ctx.handle, kid.id.clone(), lib.id.clone())
            .await
            .expect("grant");

        let svc = ctx.service(FakeOps::default());
        let party = svc.create(&admin_actor(&admin.id), item).await.unwrap();
        let party_id = party.id;
        svc.join(&ctx.actor(&kid), &party_id)
            .await
            .expect("kid joins");
        user_library::revoke(&ctx.handle, kid.id.clone(), lib.id)
            .await
            .expect("revoke");

        let err = svc
            .start(
                &admin_actor(&admin.id),
                &party_id,
                &ctx.stream,
                &ctx.playback,
                &ctx.events,
            )
            .await
            .unwrap_err();
        assert!(matches!(err, PartyError::ParticipantLostAccess(name) if name == "kid"));
    }

    #[tokio::test]
    async fn control_play_pause_broadcasts_and_guards() {
        let ctx = ctx().await;
        let alice = test_support::seed_user(&ctx.handle, "alice", true).await;
        let (_lib, item) = seed_item(&ctx, "/movies/e.mkv").await;

        let svc = ctx.service(FakeOps::default());
        let party = svc.create(&admin_actor(&alice.id), item).await.unwrap();
        let party_id = party.id;

        // Control in Lobby is rejected.
        let err = svc
            .control(
                &admin_actor(&alice.id),
                &party_id,
                PartyControl::Pause,
                &ctx.stream,
                &ctx.playback,
                &ctx.events,
            )
            .await
            .unwrap_err();
        assert!(matches!(err, PartyError::PartyEnded));

        svc.start(
            &admin_actor(&alice.id),
            &party_id,
            &ctx.stream,
            &ctx.playback,
            &ctx.events,
        )
        .await
        .expect("start");
        let mut rx = subscribe(&ctx, &party_id).await;

        svc.control(
            &admin_actor(&alice.id),
            &party_id,
            PartyControl::Pause,
            &ctx.stream,
            &ctx.playback,
            &ctx.events,
        )
        .await
        .expect("pause");
        let (name, data) = rx.recv().await.unwrap();
        assert_eq!(name, "party.transport");
        let json: Value = serde_json::from_str(&data).unwrap();
        let transport = &json["transport"];
        assert_eq!(transport["playing"], false);
        assert_eq!(transport["paused_by"]["user_id"], alice.id.to_string());

        // A non-participant cannot control.
        let stranger = test_support::seed_user(&ctx.handle, "stranger", true).await;
        let err = svc
            .control(
                &admin_actor(&stranger.id),
                &party_id,
                PartyControl::Play,
                &ctx.stream,
                &ctx.playback,
                &ctx.events,
            )
            .await
            .unwrap_err();
        assert!(matches!(err, PartyError::NotAParticipant));
    }

    #[tokio::test]
    async fn chat_text_and_reactions_broadcast_and_backfill() {
        let ctx = ctx().await;
        let alice = test_support::seed_user(&ctx.handle, "alice", true).await;
        let mom = test_support::seed_user(&ctx.handle, "mom", true).await;
        let (_lib, item) = seed_item(&ctx, "/movies/f.mkv").await;

        let svc = ctx.service(FakeOps::default());
        let party = svc.create(&admin_actor(&alice.id), item).await.unwrap();
        let party_id = party.id;
        svc.join(&admin_actor(&mom.id), &party_id).await.unwrap();
        svc.start(
            &admin_actor(&alice.id),
            &party_id,
            &ctx.stream,
            &ctx.playback,
            &ctx.events,
        )
        .await
        .expect("start");
        let mut rx = subscribe(&ctx, &party_id).await;

        // A text message — RTL body with an emoji; the wire is plain UTF-8.
        svc.send_chat(
            &admin_actor(&mom.id),
            &party_id,
            PartyChatKind::Text,
            "أحبك ❤️".into(),
        )
        .await
        .expect("text");
        let (name, data) = rx.recv().await.unwrap();
        assert_eq!(name, "party.chat");
        let json: Value = serde_json::from_str(&data).unwrap();
        assert_eq!(json["event"], "party.chat");
        assert_eq!(json["message"]["id"], 0);
        assert_eq!(json["message"]["kind"].as_str(), Some("text"));
        assert_eq!(json["message"]["user_id"], mom.id.to_string());
        assert_eq!(
            json["message"]["display_name"],
            admin_actor(&mom.id).display_name
        );
        assert_eq!(json["message"]["body"], "أحبك ❤️");

        // A reaction rides the same event and channel (the fly animation is
        // the garnish; the chat line is the record).
        svc.send_chat(
            &admin_actor(&alice.id),
            &party_id,
            PartyChatKind::Reaction,
            "🔥".into(),
        )
        .await
        .expect("reaction");
        let (name, data) = rx.recv().await.unwrap();
        assert_eq!(name, "party.chat");
        let json: Value = serde_json::from_str(&data).unwrap();
        assert_eq!(json["message"]["id"], 1);
        assert_eq!(json["message"]["kind"].as_str(), Some("reaction"));
        assert_eq!(json["message"]["user_id"], alice.id.to_string());

        // The detail carries the ring for (re)join backfill, in send order.
        let view = svc.get(&admin_actor(&alice.id), &party_id).await.unwrap();
        assert_eq!(view.recent_chat.len(), 2);
        assert_eq!(view.recent_chat[0].body, "أحبك ❤️");
        assert_eq!(view.recent_chat[1].kind, PartyChatKind::Reaction);

        // A non-participant cannot chat.
        let stranger = test_support::seed_user(&ctx.handle, "stranger", true).await;
        let err = svc
            .send_chat(
                &admin_actor(&stranger.id),
                &party_id,
                PartyChatKind::Text,
                "hi".into(),
            )
            .await
            .unwrap_err();
        assert!(matches!(err, PartyError::NotAParticipant));
    }

    #[tokio::test]
    async fn chat_validation_cooldown_and_lobby_gate() {
        let ctx = ctx().await;
        let alice = test_support::seed_user(&ctx.handle, "alice", true).await;
        let mom = test_support::seed_user(&ctx.handle, "mom", true).await;
        let (_lib, item) = seed_item(&ctx, "/movies/g.mkv").await;

        let svc = ctx.service(FakeOps::default());
        let party = svc.create(&admin_actor(&alice.id), item).await.unwrap();
        let party_id = party.id;
        svc.join(&admin_actor(&mom.id), &party_id).await.unwrap();

        // Chat is a player-only surface: a Lobby room has no chat.
        let err = svc
            .send_chat(
                &admin_actor(&alice.id),
                &party_id,
                PartyChatKind::Text,
                "hello".into(),
            )
            .await
            .unwrap_err();
        assert!(matches!(err, PartyError::PartyEnded), "got {err:?}");

        svc.start(
            &admin_actor(&alice.id),
            &party_id,
            &ctx.stream,
            &ctx.playback,
            &ctx.events,
        )
        .await
        .expect("start");

        // Empty (or control-character-only) bodies are rejected.
        for body in [String::new(), "   ".to_string(), "\u{0}\u{1}".to_string()] {
            let err = svc
                .send_chat(
                    &admin_actor(&alice.id),
                    &party_id,
                    PartyChatKind::Text,
                    body,
                )
                .await
                .unwrap_err();
            assert!(matches!(err, PartyError::ChatEmpty), "got {err:?}");
        }
        // Over-long bodies are rejected (scalar-aware cap).
        let err = svc
            .send_chat(
                &admin_actor(&alice.id),
                &party_id,
                PartyChatKind::Text,
                "x".repeat(PARTY_CHAT_MAX_LEN + 1),
            )
            .await
            .unwrap_err();
        assert!(matches!(err, PartyError::ChatTooLong), "got {err:?}");
        // Reactions must be in the whitelist.
        let err = svc
            .send_chat(
                &admin_actor(&alice.id),
                &party_id,
                PartyChatKind::Reaction,
                "🍕".into(),
            )
            .await
            .unwrap_err();
        assert!(matches!(err, PartyError::InvalidReaction), "got {err:?}");

        // The per-member cooldown throttles a burst…
        svc.send_chat(
            &admin_actor(&alice.id),
            &party_id,
            PartyChatKind::Reaction,
            "🔥".into(),
        )
        .await
        .expect("first reaction");
        let err = svc
            .send_chat(
                &admin_actor(&alice.id),
                &party_id,
                PartyChatKind::Reaction,
                "😂".into(),
            )
            .await
            .unwrap_err();
        assert!(matches!(err, PartyError::ChatThrottled), "got {err:?}");
        // …but another member is not throttled by it.
        svc.send_chat(
            &admin_actor(&mom.id),
            &party_id,
            PartyChatKind::Reaction,
            "😂".into(),
        )
        .await
        .expect("mom reacts");
    }

    #[tokio::test]
    async fn chat_ring_is_bounded_and_backfills_in_order() {
        let ctx = ctx().await;
        let alice = test_support::seed_user(&ctx.handle, "alice", true).await;
        let mom = test_support::seed_user(&ctx.handle, "mom", true).await;
        let (_lib, item) = seed_item(&ctx, "/movies/h.mkv").await;

        let svc = ctx.service(FakeOps::default());
        let party = svc.create(&admin_actor(&alice.id), item).await.unwrap();
        let party_id = party.id;
        svc.join(&admin_actor(&mom.id), &party_id).await.unwrap();
        svc.start(
            &admin_actor(&alice.id),
            &party_id,
            &ctx.stream,
            &ctx.playback,
            &ctx.events,
        )
        .await
        .expect("start");

        // Pre-fill the ring to capacity under the lock (a fast chat history
        // the per-member cooldown makes impractical to type out) — the
        // bounded ring is the property under test.
        {
            let rooms = svc.registry.rooms.read().await;
            let room = rooms.get(&party_id).unwrap();
            let mut party = room.lock().await;
            party.chat_seq = 100;
            for i in 0..PARTY_CHAT_RING_CAPACITY {
                party.chat.push_back(PartyChatMessage {
                    id: i as u64,
                    kind: PartyChatKind::Text,
                    user_id: mom.id.clone(),
                    display_name: "mom".into(),
                    avatar_key: None,
                    body: format!("m{i}"),
                });
            }
        }
        svc.send_chat(
            &admin_actor(&alice.id),
            &party_id,
            PartyChatKind::Text,
            "newest".into(),
        )
        .await
        .expect("send");

        let view = svc.get(&admin_actor(&alice.id), &party_id).await.unwrap();
        assert_eq!(view.recent_chat.len(), PARTY_CHAT_RING_CAPACITY);
        assert!(
            !view.recent_chat.iter().any(|m| m.body == "m0"),
            "the oldest message was dropped"
        );
        assert_eq!(view.recent_chat.last().unwrap().body, "newest");
    }

    #[tokio::test]
    async fn chat_recent_chat_is_seat_gated_on_get() {
        let ctx = ctx().await;
        let alice = test_support::seed_user(&ctx.handle, "alice", true).await;
        let mom = test_support::seed_user(&ctx.handle, "mom", true).await;
        let stranger = test_support::seed_user(&ctx.handle, "stranger", true).await;
        let (_lib, item) = seed_item(&ctx, "/movies/i.mkv").await;

        let svc = ctx.service(FakeOps::default());
        let party = svc.create(&admin_actor(&alice.id), item).await.unwrap();
        let party_id = party.id;
        svc.join(&admin_actor(&mom.id), &party_id).await.unwrap();
        svc.start(
            &admin_actor(&alice.id),
            &party_id,
            &ctx.stream,
            &ctx.playback,
            &ctx.events,
        )
        .await
        .expect("start");
        svc.send_chat(
            &admin_actor(&mom.id),
            &party_id,
            PartyChatKind::Text,
            "private".into(),
        )
        .await
        .expect("send");

        // A member's detail carries the ring (backfill).
        let member_view = svc.get(&admin_actor(&alice.id), &party_id).await.unwrap();
        assert_eq!(member_view.recent_chat.len(), 1);
        // A viewer who can see the item but holds NO seat sees the room, never
        // its messages (the ring is seat-gated like the room-SSE delivery).
        let stranger_view = svc
            .get(&admin_actor(&stranger.id), &party_id)
            .await
            .unwrap();
        assert!(stranger_view.recent_chat.is_empty());
        assert_eq!(stranger_view.seats.len(), 2);
    }

    #[test]
    fn reaction_whitelist_is_unique_and_intentional() {
        // The web preset strip (`PARTY_REACTION_EMOJIS` in
        // `web/src/features/party/lib/party-constants.ts`) MUST mirror this
        // set — the server rejects anything else. Pin the length + a few key
        // members so an accidental edit to either side is a visible,
        // reviewable diff.
        assert_eq!(PARTY_CHAT_REACTION_EMOJIS.len(), 10);
        let mut sorted = PARTY_CHAT_REACTION_EMOJIS.to_vec();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), PARTY_CHAT_REACTION_EMOJIS.len(), "duplicates");
        for emoji in ["❤️", "🔥", "😂"] {
            assert!(
                PARTY_CHAT_REACTION_EMOJIS.contains(&emoji),
                "missing expected reaction {emoji}"
            );
        }
    }

    #[tokio::test]
    async fn seek_within_window_does_not_remint_outside_does() {
        let ctx = ctx().await;
        let alice = test_support::seed_user(&ctx.handle, "alice", true).await;
        let (_lib, item) = seed_item(&ctx, "/movies/f.mkv").await;

        let ops = FakeOps::default();
        let svc = ctx.service(ops.clone());
        let party = svc.create(&admin_actor(&alice.id), item).await.unwrap();
        let party_id = party.id;
        svc.start(
            &admin_actor(&alice.id),
            &party_id,
            &ctx.stream,
            &ctx.playback,
            &ctx.events,
        )
        .await
        .expect("start");

        // Park the timeline at 120 s (a fresh party sits at ~0, which would
        // make any forward seek out-of-window).
        {
            let rooms = ctx.registry.rooms.read().await;
            let mut party = rooms.get(&party_id).unwrap().lock().await;
            let session = party.session.as_mut().unwrap();
            session.base_seconds = 120.0;
            session.base_timestamp = Instant::now();
        }

        // In-window backward seek → timeline update only (no new mint).
        let start_calls = ops.calls.lock().unwrap().len();
        svc.control(
            &admin_actor(&alice.id),
            &party_id,
            PartyControl::Seek { position: 60.0 },
            &ctx.stream,
            &ctx.playback,
            &ctx.events,
        )
        .await
        .expect("in-window seek");
        assert_eq!(
            ops.calls.lock().unwrap().len(),
            start_calls,
            "no ops call for an in-window seek"
        );

        // Forward beyond the live edge + lead → re-mint (end old + start new).
        svc.control(
            &admin_actor(&alice.id),
            &party_id,
            PartyControl::Seek { position: 900.0 },
            &ctx.stream,
            &ctx.playback,
            &ctx.events,
        )
        .await
        .expect("far-forward seek");
        let calls = ops.calls.lock().unwrap();
        assert!(
            calls.iter().any(|c| matches!(c, OpsCall::End { .. })),
            "old session ended"
        );
        assert!(
            calls.iter().any(|c| matches!(
                c,
                OpsCall::Start {
                    start_seconds: 900.0,
                    ..
                }
            )),
            "new session at target"
        );
    }

    #[tokio::test]
    async fn far_seek_into_the_final_second_mints_with_end_runway() {
        // MAR-049: a re-mint anchored in the very last second of content
        // produces zero segments (the encoder hits EOF before the first) and
        // "completes" instantly, stalling every member at loading — the bug
        // that showed as endless loading after a near-end forward seek. Solo
        // far-seeks cap at `end − 1 s` (HLS_END_RUNWAY_S); the party re-mint
        // must too: the anchor lands at `duration − PARTY_MINT_END_RUNWAY_S`
        // so the tail plays out to `ended`.
        let ctx = ctx().await;
        let alice = test_support::seed_user(&ctx.handle, "alice", true).await;
        let (_lib, item) = seed_item(&ctx, "/movies/endrunway.mkv").await;

        let ops = FakeOps::default();
        let svc = ctx.service(ops.clone());
        let party = svc.create(&admin_actor(&alice.id), item).await.unwrap();
        let party_id = party.id;
        svc.start(
            &admin_actor(&alice.id),
            &party_id,
            &ctx.stream,
            &ctx.playback,
            &ctx.events,
        )
        .await
        .expect("start");
        let start_calls = ops.calls.lock().unwrap().len();

        // The fake reports a 7200 s duration; a seek into the final second
        // (7199.9) must NOT mint at 7199.9 — capped to 7199.0.
        svc.control(
            &admin_actor(&alice.id),
            &party_id,
            PartyControl::Seek { position: 7_199.9 },
            &ctx.stream,
            &ctx.playback,
            &ctx.events,
        )
        .await
        .expect("final-second seek");
        let calls = ops.calls.lock().unwrap();
        assert!(calls.len() > start_calls, "a far seek re-mints");
        assert!(
            calls.iter().any(|c| matches!(
                c,
                OpsCall::Start {
                    start_seconds: 7_199.0,
                    ..
                }
            )),
            "re-mint anchor capped to duration − end runway, got {calls:?}"
        );
    }

    #[tokio::test]
    async fn connection_accounting_handles_both_arrival_orders() {
        let ctx = ctx().await;
        let alice = test_support::seed_user(&ctx.handle, "alice", true).await;
        let (_lib, item) = seed_item(&ctx, "/movies/g.mkv").await;

        let svc = ctx.service(FakeOps::default());
        let party = svc.create(&admin_actor(&alice.id), item).await.unwrap();
        let party_id = party.id;

        // Disconnect-then-connect within grace → still a member, connected.
        svc.note_disconnect(&party_id, &alice.id).await;
        assert!(svc.note_connect(&party_id, &alice.id).await);
        // Connect-then-disconnect (lobby → player overlap): a raced
        // disconnect must never mark a still-connected seat away.
        assert!(svc.note_connect(&party_id, &alice.id).await);
        svc.note_disconnect(&party_id, &alice.id).await;
        let rooms = ctx.registry.rooms.read().await;
        let room = rooms.get(&party_id).unwrap().clone();
        drop(rooms);
        let party = room.lock().await;
        let seat = party.seats.iter().find(|s| s.user_id == alice.id).unwrap();
        assert_eq!(seat.connections, 1);
        assert!(
            seat.away_since.is_none(),
            "a live connection must not start the grace clock"
        );
        drop(party);

        // A non-seat connect is refused (SSE route 404s).
        let stranger = test_support::seed_user(&ctx.handle, "stranger", true).await;
        assert!(!svc.note_connect(&party_id, &stranger.id).await);
    }

    #[tokio::test]
    async fn sweep_evicts_away_seats_and_tears_down_empty_live_room() {
        let ctx = ctx().await;
        let alice = test_support::seed_user(&ctx.handle, "alice", true).await;
        let mom = test_support::seed_user(&ctx.handle, "mom", true).await;
        let (_lib, item) = seed_item(&ctx, "/movies/h.mkv").await;

        let ops = FakeOps::default();
        let svc = ctx.service(ops.clone());
        let party = svc.create(&admin_actor(&alice.id), item).await.unwrap();
        let party_id = party.id;
        svc.join(&admin_actor(&mom.id), &party_id).await.unwrap();
        svc.start(
            &admin_actor(&alice.id),
            &party_id,
            &ctx.stream,
            &ctx.playback,
            &ctx.events,
        )
        .await
        .expect("start");

        // Both seats' SSEs drop and stay dropped past the grace.
        let future = Instant::now() + PARTY_SEAT_DISCONNECT_GRACE + Duration::from_secs(1);
        svc.sweep_tick(future, &ctx.stream, &ctx.playback, &ctx.events)
            .await;

        assert!(
            ctx.registry.rooms.read().await.is_empty(),
            "empty room torn down"
        );
        let calls = ops.calls.lock().unwrap();
        assert!(
            calls.iter().any(|c| matches!(c, OpsCall::End { .. })),
            "shared session ended at teardown"
        );
    }

    #[tokio::test]
    async fn sweep_keeps_seats_within_grace() {
        let ctx = ctx().await;
        let alice = test_support::seed_user(&ctx.handle, "alice", true).await;
        let (_lib, item) = seed_item(&ctx, "/movies/i.mkv").await;

        let svc = ctx.service(FakeOps::default());
        let _ = svc.create(&admin_actor(&alice.id), item).await.unwrap();
        let within = Instant::now() + PARTY_SEAT_DISCONNECT_GRACE - Duration::from_secs(1);
        svc.sweep_tick(within, &ctx.stream, &ctx.playback, &ctx.events)
            .await;
        assert!(
            !ctx.registry.rooms.read().await.is_empty(),
            "room survives within the grace"
        );
    }

    #[tokio::test]
    async fn sweep_keeps_the_party_alive_when_the_item_completes() {
        // MAR-049 1S: the party ends by presence, never by encoder exit. A
        // completed session (end of item) is a NORMAL state — the room stays,
        // members keep control (pause/seek — including a far seek that
        // re-mints) through the tail served from disk, and teardown is left
        // to the seat-grace pass when the members leave. No party.ended, no
        // permit prune, no session end at completion.
        let ctx = ctx().await;
        let alice = test_support::seed_user(&ctx.handle, "alice", true).await;
        let (_lib, item) = seed_item(&ctx, "/movies/j.mkv").await;

        let ops = FakeOps {
            completed: Arc::new(StdMutex::new(true)),
            ..Default::default()
        };
        let svc = ctx.service(ops.clone());
        let party = svc.create(&admin_actor(&alice.id), item).await.unwrap();
        let party_id = party.id;
        svc.start(
            &admin_actor(&alice.id),
            &party_id,
            &ctx.stream,
            &ctx.playback,
            &ctx.events,
        )
        .await
        .expect("start");

        let mut rx = subscribe(&ctx, &party_id).await;
        // Within the seat grace: the session-health pass must run while the
        // seat is still present (a future past the grace would evict it and
        // tear down via the empty-room path instead).
        let future = Instant::now() + PARTY_SEAT_DISCONNECT_GRACE - Duration::from_secs(1);
        svc.sweep_tick(future, &ctx.stream, &ctx.playback, &ctx.events)
            .await;

        // The room and its seat survive item completion.
        assert!(
            !ctx.registry.rooms.read().await.is_empty(),
            "party survives completion"
        );
        assert!(
            ctx.registry
                .contains_participant(&party_id, &alice.id)
                .await,
            "the seat survives completion"
        );
        // Completion is not a room-end path: no session end, no permit prune,
        // and no party.ended broadcast (a quiet room channel proves it).
        let calls = ops.calls.lock().unwrap().clone();
        assert!(!calls.iter().any(|c| matches!(c, OpsCall::End { .. })));
        assert!(!calls.iter().any(|c| matches!(c, OpsCall::Prune { .. })));
        assert!(
            tokio::time::timeout(Duration::from_millis(250), rx.recv())
                .await
                .is_err(),
            "no party.ended on completion"
        );

        // Members still control the room through the completed tail: a pause
        // is a plain timeline state change, and a far seek re-mints the
        // shared session (the user-facing regression: "seeking dies when the
        // party is over" — the party is NOT over at completion).
        svc.control(
            &admin_actor(&alice.id),
            &party_id,
            PartyControl::Pause,
            &ctx.stream,
            &ctx.playback,
            &ctx.events,
        )
        .await
        .expect("pause after completion");
        assert!(
            matches!(
                rx.recv().await,
                Ok((name, _)) if name == "party.transport"
            ),
            "pause broadcasts the transport"
        );
        svc.control(
            &admin_actor(&alice.id),
            &party_id,
            PartyControl::Seek { position: 5_000.0 },
            &ctx.stream,
            &ctx.playback,
            &ctx.events,
        )
        .await
        .expect("far seek after completion re-mints");
        let calls = ops.calls.lock().unwrap().clone();
        assert!(
            calls.iter().any(|c| matches!(c, OpsCall::End { .. })),
            "the completed session was ended by the re-mint"
        );
        assert!(
            calls.iter().any(|c| matches!(
                c,
                OpsCall::Start {
                    start_seconds: 5000.0,
                    ..
                }
            )),
            "the far seek minted a new session"
        );
    }

    #[tokio::test]
    async fn sweep_remints_a_gone_session_then_gives_up() {
        let ctx = ctx().await;
        let alice = test_support::seed_user(&ctx.handle, "alice", true).await;
        let (_lib, item) = seed_item(&ctx, "/movies/k.mkv").await;

        // Only the initial mint may succeed — every re-mint fails with a
        // GENUINE encoder error (NoPlayableContent), the failure class the
        // retry ceiling exists for. (Busy — a held slot — is deferred, not
        // ceiling-consuming; see `recover_session_defers_busy_...`.)
        let ops = FakeOps {
            starts_allowed: Arc::new(StdMutex::new(1)),
            fail_hard: Arc::new(StdMutex::new(true)),
            ..Default::default()
        };
        let svc = ctx.service(ops.clone());
        let party = svc.create(&admin_actor(&alice.id), item).await.unwrap();
        let party_id = party.id;
        svc.start(
            &admin_actor(&alice.id),
            &party_id,
            &ctx.stream,
            &ctx.playback,
            &ctx.events,
        )
        .await
        .expect("start");

        // Crash the session (admin kill / ffmpeg death): the fake drops it
        // from its live set, so session_completed reports None.
        let sid = {
            let rooms = ctx.registry.rooms.read().await;
            let session_id = rooms
                .get(&party_id)
                .unwrap()
                .lock()
                .await
                .session
                .as_ref()
                .unwrap()
                .session_id
                .clone();
            drop(rooms);
            session_id
        };
        ops.end_session(&sid, &alice.id, true).await.unwrap();

        // Each sweep attempts a re-mint that fails; past the ceiling the
        // party ends stream_failed and the room is removed.
        let mut sweeps = 0;
        for _ in 0..=PARTY_MINT_RETRY_CEILING + 1 {
            svc.sweep_tick(Instant::now(), &ctx.stream, &ctx.playback, &ctx.events)
                .await;
            sweeps += 1;
            if ctx.registry.rooms.read().await.is_empty() {
                break;
            }
        }
        assert!(
            sweeps <= PARTY_MINT_RETRY_CEILING + 1,
            "terminated after the ceiling"
        );
        assert!(
            ctx.registry.rooms.read().await.is_empty(),
            "party ended after the retry ceiling"
        );
        // The initial mint succeeded; every re-mint failed with Busy, so no
        // further Start call was ever recorded — the retry ceiling is what
        // ended the party.
        let starts = ops
            .calls
            .lock()
            .unwrap()
            .iter()
            .filter(|c| matches!(c, OpsCall::Start { .. }))
            .count();
        assert_eq!(starts, 1);
        // The retry ceiling is a room-end path too — the party-keyed permit
        // is pruned rather than leaked.
        assert!(ops
            .calls
            .lock()
            .unwrap()
            .iter()
            .any(|c| matches!(c, OpsCall::Prune { party_id: pid } if *pid == party_id)));
    }

    #[tokio::test]
    async fn recover_session_defers_busy_without_consuming_the_retry_ceiling() {
        // gauntlet M5: a crashed session whose re-mint hits the HELD transcode
        // slot (Busy) must not consume the retry ceiling. Busy is transient —
        // the slot frees by itself and needs no anchor change — so three busy
        // sweeps must NOT end a room whose crash was perfectly recoverable.
        let ctx = ctx().await;
        let alice = test_support::seed_user(&ctx.handle, "alice", true).await;
        let (_lib, item) = seed_item(&ctx, "/movies/busy.mkv").await;

        // Only the initial mint may succeed; every re-mint hits Busy.
        let ops = FakeOps {
            starts_allowed: Arc::new(StdMutex::new(1)),
            ..Default::default()
        };
        let svc = ctx.service(ops.clone());
        let party = svc.create(&admin_actor(&alice.id), item).await.unwrap();
        let party_id = party.id;
        svc.start(
            &admin_actor(&alice.id),
            &party_id,
            &ctx.stream,
            &ctx.playback,
            &ctx.events,
        )
        .await
        .expect("start");

        // Crash the session (admin kill).
        let sid = {
            let rooms = ctx.registry.rooms.read().await;
            let session_id = rooms
                .get(&party_id)
                .unwrap()
                .lock()
                .await
                .session
                .as_ref()
                .unwrap()
                .session_id
                .clone();
            drop(rooms);
            session_id
        };
        ops.end_session(&sid, &alice.id, true).await.unwrap();

        // Far past the old ceiling, the room is still alive: every sweep
        // defers on Busy instead of ending the party stream_failed.
        for _ in 0..=(PARTY_MINT_RETRY_CEILING + 2) {
            svc.sweep_tick(Instant::now(), &ctx.stream, &ctx.playback, &ctx.events)
                .await;
        }
        assert!(
            !ctx.registry.rooms.read().await.is_empty(),
            "a busy-slot crash must not end the party"
        );
        assert!(
            ctx.registry
                .contains_participant(&party_id, &alice.id)
                .await,
            "the seat survives the deferred recoveries"
        );
        let starts = ops
            .calls
            .lock()
            .unwrap()
            .iter()
            .filter(|c| matches!(c, OpsCall::Start { .. }))
            .count();
        assert_eq!(
            starts, 1,
            "the slot stayed held — only the initial mint ran"
        );
    }

    #[tokio::test]
    async fn last_leave_racing_start_never_orphans_the_mint() {
        // gauntlet H1: `start` re-checks the room under the session-op lock
        // before minting, so a teardown that wins the op lock first (the last
        // member left while start's DB phase ran) can never be followed by a
        // mint into the void. Pre-fix, that window orphaned the fresh
        // session: nothing ended it (it held the transcode slot until the
        // idle reaper) and its party-keyed per-user permit entry leaked.
        let ctx = ctx().await;
        let alice = test_support::seed_user(&ctx.handle, "alice", true).await;
        let (_lib, item) = seed_item(&ctx, "/movies/h1.mkv").await;

        let ops = FakeOps {
            mint_delay: Some(Duration::from_millis(30)),
            ..Default::default()
        };
        let svc = ctx.service(ops.clone());
        let party = svc.create(&admin_actor(&alice.id), item).await.unwrap();
        let party_id = party.id;

        // Race the last member's leave against start: every interleaving is
        // legal (start may win and briefly go Live before the teardown that
        // follows the empty room, or the teardown may win and start fails
        // cleanly) — but the minted session must NEVER outlive the room.
        let actor = admin_actor(&alice.id);
        let (start_res, _leave_res) = tokio::join!(
            svc.start(&actor, &party_id, &ctx.stream, &ctx.playback, &ctx.events,),
            async { svc.leave(&actor, &party_id).await },
        );
        let _ = start_res;
        // Let an in-flight teardown settle.
        tokio::time::sleep(Duration::from_millis(60)).await;

        assert!(ctx.registry.rooms.read().await.is_empty(), "room torn down");
        assert!(
            ops.live.lock().unwrap().is_empty(),
            "no orphaned session — every minted session was ended or never minted"
        );
    }

    #[tokio::test]
    async fn concurrent_starts_serialize_without_a_wasted_mint() {
        // The H1 re-check also serializes two concurrent Starts BEFORE the
        // mint: the loser re-checks under the op lock, sees Live, and returns
        // AlreadyStarted without minting a session that phase 4 would have to
        // mint and then immediately end (the pre-fix behavior).
        let ctx = ctx().await;
        let alice = test_support::seed_user(&ctx.handle, "alice", true).await;
        let mom = test_support::seed_user(&ctx.handle, "mom", true).await;
        let (_lib, item) = seed_item(&ctx, "/movies/startrace.mkv").await;

        let ops = FakeOps {
            mint_delay: Some(Duration::from_millis(50)),
            ..Default::default()
        };
        let svc = ctx.service(ops.clone());
        let party = svc.create(&admin_actor(&alice.id), item).await.unwrap();
        let party_id = party.id;
        svc.join(&admin_actor(&mom.id), &party_id).await.unwrap();

        let alice_actor = admin_actor(&alice.id);
        let mom_actor = admin_actor(&mom.id);
        let (a, b) = tokio::join!(
            svc.start(
                &alice_actor,
                &party_id,
                &ctx.stream,
                &ctx.playback,
                &ctx.events,
            ),
            svc.start(
                &mom_actor,
                &party_id,
                &ctx.stream,
                &ctx.playback,
                &ctx.events,
            ),
        );
        assert!(a.is_ok() || b.is_ok());
        assert!(a.is_err() || b.is_err(), "one start wins");
        assert!(matches!(
            a.as_ref().err().or(b.as_ref().err()),
            Some(PartyError::AlreadyStarted)
        ));

        // Exactly ONE mint: the loser returned before minting (no wasted
        // session minted and ended).
        let starts = ops
            .calls
            .lock()
            .unwrap()
            .iter()
            .filter(|c| matches!(c, OpsCall::Start { .. }))
            .count();
        assert_eq!(starts, 1, "the loser must not mint: {starts:?}");
    }

    #[tokio::test]
    async fn create_dedupe_seat_gates_the_chat_ring() {
        // gauntlet M1: when create returns the EXISTING room for an item (the
        // create-or-return dedupe), a caller holding NO seat must get the same
        // seat-gated view as `get` — never the members' chat.
        let ctx = ctx().await;
        let alice = test_support::seed_user(&ctx.handle, "alice", true).await;
        let mom = test_support::seed_user(&ctx.handle, "mom", true).await;
        let stranger = test_support::seed_user(&ctx.handle, "stranger", true).await;
        let (_lib, item) = seed_item(&ctx, "/movies/dedupe.mkv").await;

        let svc = ctx.service(FakeOps::default());
        let party = svc
            .create(&admin_actor(&alice.id), item.clone())
            .await
            .unwrap();
        let party_id = party.id;
        svc.join(&admin_actor(&mom.id), &party_id).await.unwrap();
        svc.start(
            &admin_actor(&alice.id),
            &party_id,
            &ctx.stream,
            &ctx.playback,
            &ctx.events,
        )
        .await
        .expect("start");
        svc.send_chat(
            &admin_actor(&mom.id),
            &party_id,
            PartyChatKind::Text,
            "private".into(),
        )
        .await
        .expect("send");

        // A non-member's create for the same item returns the live room with
        // the ring emptied (the caller is not part of the conversation).
        let stranger_view = svc
            .create(&admin_actor(&stranger.id), item.clone())
            .await
            .unwrap();
        assert_eq!(stranger_view.id, party_id);
        assert!(stranger_view.recent_chat.is_empty(), "dedupe is seat-gated");
        // A member's redundant create still sees the ring (backfill).
        let member_view = svc.create(&admin_actor(&alice.id), item).await.unwrap();
        assert_eq!(member_view.recent_chat.len(), 1);
    }

    #[tokio::test]
    async fn per_user_room_quota_limits_create_and_join() {
        // gauntlet M3: one user must not be able to fill the registry alone
        // by holding a seat in a party per viewable item. Create is the
        // strict gate (registry write lock); join is best-effort.
        let ctx = ctx().await;
        let alice = test_support::seed_user(&ctx.handle, "alice", true).await;
        let mom = test_support::seed_user(&ctx.handle, "mom", true).await;
        let lib = test_support::seed_library(
            &ctx.handle,
            "QuotaLib",
            crate::models::library::LibraryType::Movie,
            "",
        )
        .await;

        let svc = ctx.service(FakeOps::default());
        // Alice opens the cap's worth of rooms on distinct items.
        let mut party_ids = Vec::new();
        for n in 0..PARTY_MAX_ACTIVE_ROOMS_PER_USER {
            let item = test_support::seed_media_item(
                &ctx.handle,
                &lib.id,
                &format!("/movies/quota{n}.mkv"),
            )
            .await
            .id;
            let party = svc.create(&admin_actor(&alice.id), item).await.unwrap();
            party_ids.push(party.id);
        }
        // The next create is refused (per-user bound), even though the global
        // registry cap is nowhere near.
        let over = test_support::seed_media_item(&ctx.handle, &lib.id, "/movies/quota-over.mkv")
            .await
            .id;
        let err = svc.create(&admin_actor(&alice.id), over).await.unwrap_err();
        assert!(
            matches!(err, PartyError::TooManyActiveParties),
            "got {err:?}"
        );

        // Join is bounded the same way: mom joins alice's rooms up to the
        // cap, then a further join is refused even though the room exists.
        for pid in &party_ids {
            svc.join(&ctx.actor(&mom), pid).await.expect("mom joins");
        }
        let host = test_support::seed_user(&ctx.handle, "host", true).await;
        let join_over =
            test_support::seed_media_item(&ctx.handle, &lib.id, "/movies/join-over.mkv")
                .await
                .id;
        let party = svc.create(&admin_actor(&host.id), join_over).await.unwrap();
        let err = svc.join(&ctx.actor(&mom), &party.id).await.unwrap_err();
        assert!(
            matches!(err, PartyError::TooManyActiveParties),
            "got {err:?}"
        );
    }

    #[tokio::test]
    async fn per_seat_sse_connections_are_capped() {
        // gauntlet M3: a member's room events fan out once per open
        // connection — excess connections are refused (the SSE route 404s)
        // instead of multiplying every broadcast for everyone.
        let ctx = ctx().await;
        let alice = test_support::seed_user(&ctx.handle, "alice", true).await;
        let (_lib, item) = seed_item(&ctx, "/movies/cap.mkv").await;

        let svc = ctx.service(FakeOps::default());
        let party = svc.create(&admin_actor(&alice.id), item).await.unwrap();
        let party_id = party.id;

        for _ in 0..PARTY_MAX_CONNECTIONS_PER_SEAT {
            assert!(
                svc.note_connect(&party_id, &alice.id).await,
                "within the cap"
            );
        }
        assert!(
            !svc.note_connect(&party_id, &alice.id).await,
            "past the cap the connect is refused"
        );
        // The refused connect did not mutate the seat.
        let rooms = ctx.registry.rooms.read().await;
        let party = rooms.get(&party_id).unwrap().lock().await;
        let seat = party.seats.iter().find(|s| s.user_id == alice.id).unwrap();
        assert_eq!(seat.connections, PARTY_MAX_CONNECTIONS_PER_SEAT);
    }

    #[tokio::test]
    async fn chat_strips_bidi_override_controls() {
        // gauntlet L4: bidi override/isolate controls (Cf, missed by
        // is_control) could visually reorder a message inside its dir="auto"
        // bubble — they are stripped server-side with the Cc controls.
        let ctx = ctx().await;
        let alice = test_support::seed_user(&ctx.handle, "alice", true).await;
        let (_lib, item) = seed_item(&ctx, "/movies/bidi.mkv").await;

        let svc = ctx.service(FakeOps::default());
        let party = svc.create(&admin_actor(&alice.id), item).await.unwrap();
        let party_id = party.id;
        svc.start(
            &admin_actor(&alice.id),
            &party_id,
            &ctx.stream,
            &ctx.playback,
            &ctx.events,
        )
        .await
        .expect("start");

        svc.send_chat(
            &admin_actor(&alice.id),
            &party_id,
            PartyChatKind::Text,
            "looks normal\u{202E}evil".into(),
        )
        .await
        .expect("send");
        // An override-only body is stripped to emptiness → rejected.
        let err = svc
            .send_chat(
                &admin_actor(&alice.id),
                &party_id,
                PartyChatKind::Text,
                "\u{2066}\u{2069}".into(),
            )
            .await
            .unwrap_err();
        assert!(matches!(err, PartyError::ChatEmpty), "got {err:?}");

        let view = svc.get(&admin_actor(&alice.id), &party_id).await.unwrap();
        assert_eq!(view.recent_chat.len(), 1);
        assert_eq!(view.recent_chat[0].body, "looks normalevil");
    }

    #[tokio::test]
    async fn seek_just_before_the_window_start_clamps_up() {
        // gauntlet M6: a backward nudge into [session_start − 1, session_start)
        // passes the in-window predicate (sparing a re-mint) but has no
        // encoded content — the applied anchor must clamp UP to the window
        // start so clients' media-time mapping never goes negative and the
        // seek is not silently swallowed.
        let ctx = ctx().await;
        let alice = test_support::seed_user(&ctx.handle, "alice", true).await;
        let (_lib, item) = seed_item(&ctx, "/movies/subwindow.mkv").await;

        let ops = FakeOps::default();
        let svc = ctx.service(ops.clone());
        let party = svc.create(&admin_actor(&alice.id), item).await.unwrap();
        let party_id = party.id;
        svc.start(
            &admin_actor(&alice.id),
            &party_id,
            &ctx.stream,
            &ctx.playback,
            &ctx.events,
        )
        .await
        .expect("start");
        // Park the timeline in a window that started at 60 s.
        {
            let rooms = ctx.registry.rooms.read().await;
            let mut party = rooms.get(&party_id).unwrap().lock().await;
            let session = party.session.as_mut().unwrap();
            session.session_start_seconds = 60.0;
            session.base_seconds = 120.0;
            session.base_timestamp = Instant::now();
        }

        let calls_before = ops.calls.lock().unwrap().len();
        svc.control(
            &admin_actor(&alice.id),
            &party_id,
            PartyControl::Seek { position: 59.5 },
            &ctx.stream,
            &ctx.playback,
            &ctx.events,
        )
        .await
        .expect("in-window seek");
        assert_eq!(
            ops.calls.lock().unwrap().len(),
            calls_before,
            "no re-mint for a near-window backward nudge"
        );
        let rooms = ctx.registry.rooms.read().await;
        let party = rooms.get(&party_id).unwrap().lock().await;
        let session = party.session.as_ref().unwrap();
        assert!(
            (session.base_seconds - 60.0).abs() < 1e-6,
            "anchor clamped up to the window start, got base_seconds={}",
            session.base_seconds
        );
        assert!(session.base_seconds >= session.session_start_seconds - 1e-9);
    }

    #[tokio::test]
    async fn leave_removes_the_seat_and_last_leave_tears_down() {
        let ctx = ctx().await;
        let alice = test_support::seed_user(&ctx.handle, "alice", true).await;
        let mom = test_support::seed_user(&ctx.handle, "mom", true).await;
        let (_lib, item) = seed_item(&ctx, "/movies/l.mkv").await;

        let ops = FakeOps::default();
        let svc = ctx.service(ops.clone());
        let party = svc.create(&admin_actor(&alice.id), item).await.unwrap();
        let party_id = party.id;
        svc.join(&admin_actor(&mom.id), &party_id).await.unwrap();

        svc.leave(&admin_actor(&alice.id), &party_id)
            .await
            .expect("alice leaves");
        let rooms = ctx.registry.rooms.read().await;
        let room = rooms.get(&party_id).unwrap().clone();
        drop(rooms);
        let party = room.lock().await;
        assert_eq!(party.seats.len(), 1);
        assert_eq!(party.seats[0].user_id, mom.id);
        drop(party);

        svc.leave(&admin_actor(&mom.id), &party_id)
            .await
            .expect("mom leaves");
        assert!(
            ctx.registry.rooms.read().await.is_empty(),
            "last leave tears the room down"
        );
    }

    #[tokio::test]
    async fn party_full_is_enforced() {
        let ctx = ctx().await;
        let alice = test_support::seed_user(&ctx.handle, "alice", true).await;
        let (_lib, item) = seed_item(&ctx, "/movies/m.mkv").await;

        let svc = ctx.service(FakeOps::default());
        let party = svc.create(&admin_actor(&alice.id), item).await.unwrap();
        let party_id = party.id;
        for n in 0..(PARTY_MAX_PARTICIPANTS - 1) {
            let user = test_support::seed_user(&ctx.handle, &format!("user{n}"), true).await;
            svc.join(&admin_actor(&user.id), &party_id)
                .await
                .expect("join");
        }
        let overflow = test_support::seed_user(&ctx.handle, "overflow", true).await;
        let err = svc
            .join(&admin_actor(&overflow.id), &party_id)
            .await
            .unwrap_err();
        assert!(matches!(err, PartyError::PartyFull));
    }

    #[tokio::test]
    async fn sweep_recovery_preserves_paused_state() {
        // A crashed session must recover at the current position WITH its
        // transport state — a paused party recovers paused, never silently
        // playing (pause/resume are authoritative timeline state).
        let ctx = ctx().await;
        let alice = test_support::seed_user(&ctx.handle, "alice", true).await;
        let mom = test_support::seed_user(&ctx.handle, "mom", true).await;
        let (_lib, item) = seed_item(&ctx, "/movies/paused.mkv").await;

        let ops = FakeOps::default();
        let svc = ctx.service(ops.clone());
        let party = svc.create(&admin_actor(&alice.id), item).await.unwrap();
        let party_id = party.id;
        svc.join(&admin_actor(&mom.id), &party_id).await.unwrap();
        svc.start(
            &admin_actor(&alice.id),
            &party_id,
            &ctx.stream,
            &ctx.playback,
            &ctx.events,
        )
        .await
        .expect("start");

        // Mom pauses the room at 600 s.
        {
            let rooms = ctx.registry.rooms.read().await;
            let mut party = rooms.get(&party_id).unwrap().lock().await;
            let session = party.session.as_mut().unwrap();
            session.base_seconds = 600.0;
            session.base_timestamp = Instant::now();
        }
        svc.control(
            &admin_actor(&mom.id),
            &party_id,
            PartyControl::Pause,
            &ctx.stream,
            &ctx.playback,
            &ctx.events,
        )
        .await
        .expect("pause");

        // Crash the shared session.
        let sid = {
            let rooms = ctx.registry.rooms.read().await;
            let session_id = rooms
                .get(&party_id)
                .unwrap()
                .lock()
                .await
                .session
                .as_ref()
                .unwrap()
                .session_id
                .clone();
            drop(rooms);
            session_id
        };
        ops.end_session(&sid, &alice.id, true).await.unwrap();

        // The sweep recovers — within the seat grace, so the room isn't
        // torn down first.
        svc.sweep_tick(Instant::now(), &ctx.stream, &ctx.playback, &ctx.events)
            .await;

        let rooms = ctx.registry.rooms.read().await;
        let party = rooms.get(&party_id).unwrap().lock().await;
        let session = party.session.as_ref().unwrap();
        assert_ne!(session.session_id, sid, "a fresh session was minted");
        assert!(
            !session.playing,
            "a paused party recovers PAUSED, not playing"
        );
        assert_eq!(session.paused_by.as_ref(), Some(&mom.id));
        assert!(
            (session.position_at(Instant::now()) - 600.0).abs() < 1.0,
            "recovered at the paused position"
        );
        drop(party);
        drop(rooms);
        // The mint targeted the paused position (sub-second drift tolerated —
        // the timeline was parked at 600 and paused a moment later).
        assert!(ops.calls.lock().unwrap().iter().any(|c| matches!(
            c,
            OpsCall::Start {
                start_seconds,
                ..
            } if (*start_seconds - 600.0).abs() < 1.0
        )));
    }

    #[tokio::test]
    async fn registry_transport_playing_tracks_the_room_timeline() {
        // The HLS resume gate's view of the room (MAR-049): `Some(playing)`
        // once Live with a session, `None` for Lobby rooms and gone rooms —
        // a paused room must report paused so a join never wakes its
        // suspended transcode.
        let ctx = ctx().await;
        let alice = test_support::seed_user(&ctx.handle, "alice", true).await;
        let (_lib, item) = seed_item(&ctx, "/movies/playing.mkv").await;

        let ops = FakeOps::default();
        let svc = ctx.service(ops.clone());
        let party = svc.create(&admin_actor(&alice.id), item).await.unwrap();
        let party_id = party.id;

        // Lobby — no session yet.
        assert_eq!(
            ctx.registry.transport_playing(&party_id).await,
            None,
            "a Lobby room has no timeline"
        );

        svc.start(
            &admin_actor(&alice.id),
            &party_id,
            &ctx.stream,
            &ctx.playback,
            &ctx.events,
        )
        .await
        .expect("start");
        assert_eq!(
            ctx.registry.transport_playing(&party_id).await,
            Some(true),
            "a started room plays"
        );

        svc.control(
            &admin_actor(&alice.id),
            &party_id,
            PartyControl::Pause,
            &ctx.stream,
            &ctx.playback,
            &ctx.events,
        )
        .await
        .expect("pause");
        assert_eq!(
            ctx.registry.transport_playing(&party_id).await,
            Some(false),
            "a paused room reports paused"
        );

        // Unknown party ids read None (the resume gate treats them as solo).
        let unknown = PartyId::parse_str("00000000-0000-4000-8000-000000000000").expect("valid id");
        assert_eq!(ctx.registry.transport_playing(&unknown).await, None);
    }

    #[tokio::test]
    async fn concurrent_far_seeks_serialize_session_replacement() {
        // Two simultaneous out-of-window seeks must NOT both end the same old
        // session and mint over each other (the HLS same-client replacement
        // would cancel one of the new sessions, leaving Party.session pointing
        // at a dead id). Replacement is serialized: the loser re-evaluates
        // against the winner's fresh session. The fake's mint delay makes the
        // overlap deterministic.
        let ctx = ctx().await;
        let alice = test_support::seed_user(&ctx.handle, "alice", true).await;
        let mom = test_support::seed_user(&ctx.handle, "mom", true).await;
        let (_lib, item) = seed_item(&ctx, "/movies/race.mkv").await;

        let ops = FakeOps {
            mint_delay: Some(Duration::from_millis(50)),
            ..Default::default()
        };
        let svc = ctx.service(ops.clone());
        let party = svc.create(&admin_actor(&alice.id), item).await.unwrap();
        let party_id = party.id;
        svc.join(&admin_actor(&mom.id), &party_id).await.unwrap();
        svc.start(
            &admin_actor(&alice.id),
            &party_id,
            &ctx.stream,
            &ctx.playback,
            &ctx.events,
        )
        .await
        .expect("start");
        // Park the timeline at 120 s so both seeks are out-of-window.
        {
            let rooms = ctx.registry.rooms.read().await;
            let mut party = rooms.get(&party_id).unwrap().lock().await;
            let session = party.session.as_mut().unwrap();
            session.base_seconds = 120.0;
            session.base_timestamp = Instant::now();
        }

        let alice_actor = admin_actor(&alice.id);
        let mom_actor = admin_actor(&mom.id);
        let (a, b) = tokio::join!(
            svc.control(
                &alice_actor,
                &party_id,
                PartyControl::Seek { position: 900.0 },
                &ctx.stream,
                &ctx.playback,
                &ctx.events,
            ),
            svc.control(
                &mom_actor,
                &party_id,
                PartyControl::Seek { position: 1_800.0 },
                &ctx.stream,
                &ctx.playback,
                &ctx.events,
            ),
        );
        a.expect("alice seek");
        b.expect("mom seek");

        // Clone the call log out of the lock before the assertions (the guard
        // must not survive into the awaits below).
        let calls = ops.calls.lock().unwrap().clone();
        // The original session is ended exactly once — a serialized
        // replacement never double-ends (the old code ended it once per
        // concurrent remint).
        let mut ends: Vec<String> = calls
            .iter()
            .filter_map(|c| match c {
                OpsCall::End { session_id } => Some(session_id.clone()),
                _ => None,
            })
            .collect();
        let unique: HashSet<&String> = ends.iter().collect();
        assert_eq!(
            ends.len(),
            unique.len(),
            "no session may be ended twice: {ends:?}"
        );
        ends.sort();
        // Both far targets were applied (the loser re-evaluated and re-minted
        // at its own target rather than being dropped).
        let starts: Vec<f64> = calls
            .iter()
            .filter_map(|c| match c {
                OpsCall::Start { start_seconds, .. } => Some(*start_seconds),
                _ => None,
            })
            .collect();
        assert_eq!(starts.len(), 3, "initial + two re-mints: {starts:?}");
        assert!(starts.contains(&900.0) && starts.contains(&1_800.0));

        // Party.session points at a LIVE session (never a cancelled one), and
        // exactly one session is left live in the fake registry.
        let (final_id, live) = {
            let rooms = ctx.registry.rooms.read().await;
            let final_id = rooms
                .get(&party_id)
                .unwrap()
                .lock()
                .await
                .session
                .as_ref()
                .unwrap()
                .session_id
                .clone();
            drop(rooms);
            (final_id, ops.live.lock().unwrap().clone())
        };
        assert_eq!(live.len(), 1, "only the last session stays live");
        assert!(
            live.contains(&final_id),
            "party.session is the live session"
        );
    }

    #[tokio::test]
    async fn teardown_waits_for_an_inflight_remint_and_leaves_no_orphan() {
        // A teardown (last member leaves) racing a control-driven re-mint must
        // not land between the mint and its apply — that would orphan the
        // freshly minted session (a live transcode, never ended, holding the
        // slot until the idle reaper). The teardown serializes behind the
        // in-flight remint and ends the session the room CURRENTLY has.
        let ctx = ctx().await;
        let alice = test_support::seed_user(&ctx.handle, "alice", true).await;
        let mom = test_support::seed_user(&ctx.handle, "mom", true).await;
        let (_lib, item) = seed_item(&ctx, "/movies/orphan.mkv").await;

        let ops = FakeOps {
            mint_delay: Some(Duration::from_millis(50)),
            ..Default::default()
        };
        let svc = ctx.service(ops.clone());
        let party = svc.create(&admin_actor(&alice.id), item).await.unwrap();
        let party_id = party.id;
        svc.join(&admin_actor(&mom.id), &party_id).await.unwrap();
        svc.start(
            &admin_actor(&alice.id),
            &party_id,
            &ctx.stream,
            &ctx.playback,
            &ctx.events,
        )
        .await
        .expect("start");
        {
            let rooms = ctx.registry.rooms.read().await;
            let mut party = rooms.get(&party_id).unwrap().lock().await;
            let session = party.session.as_mut().unwrap();
            session.base_seconds = 120.0;
            session.base_timestamp = Instant::now();
        }

        // Kick off a far seek (mint in flight for ~50 ms), leave mom, then
        // let alice's leave empty the room WHILE the remint is mid-mint.
        let task_svc = svc.clone();
        let task_stream = ctx.stream.clone();
        let task_playback = ctx.playback.clone();
        let task_events = ctx.events.clone();
        let task_party = party_id.clone();
        let task_alice = alice.id.clone();
        let remint = tokio::spawn(async move {
            task_svc
                .control(
                    &admin_actor(&task_alice),
                    &task_party,
                    PartyControl::Seek { position: 900.0 },
                    &task_stream,
                    &task_playback,
                    &task_events,
                )
                .await
        });
        svc.leave(&admin_actor(&mom.id), &party_id)
            .await
            .expect("mom leaves");
        tokio::time::sleep(Duration::from_millis(20)).await;
        svc.leave(&admin_actor(&alice.id), &party_id)
            .await
            .expect("alice leaves");
        remint.await.expect("task").expect("remint completes");

        assert!(ctx.registry.rooms.read().await.is_empty(), "room torn down");
        let live = ops.live.lock().unwrap().clone();
        assert!(
            live.is_empty(),
            "no orphaned session — the teardown ended the remint's session"
        );
        // The remint itself ran (two starts: initial + the in-flight re-mint).
        let starts = ops
            .calls
            .lock()
            .unwrap()
            .iter()
            .filter(|c| matches!(c, OpsCall::Start { .. }))
            .count();
        assert_eq!(starts, 2);
    }

    #[tokio::test]
    async fn heartbeat_broadcasts_only_while_playing() {
        // The 1 Hz heartbeat keeps followers drift-corrected WHILE PLAYING;
        // a paused party is static (its pause already re-anchored everyone)
        // and must keep the channel quiet.
        let ctx = ctx().await;
        let alice = test_support::seed_user(&ctx.handle, "alice", true).await;
        let mom = test_support::seed_user(&ctx.handle, "mom", true).await;
        let (_lib, item) = seed_item(&ctx, "/movies/hb.mkv").await;

        let svc = ctx.service(FakeOps::default());
        let party = svc.create(&admin_actor(&alice.id), item).await.unwrap();
        let party_id = party.id;
        svc.join(&admin_actor(&mom.id), &party_id).await.unwrap();
        svc.start(
            &admin_actor(&alice.id),
            &party_id,
            &ctx.stream,
            &ctx.playback,
            &ctx.events,
        )
        .await
        .expect("start");
        // Subscribe after start so the queue starts clean.
        let mut rx = subscribe(&ctx, &party_id).await;

        // Playing → every heartbeat emits an authoritative transport snapshot.
        svc.heartbeat_tick(Instant::now()).await;
        let (name, data) = tokio::time::timeout(Duration::from_secs(1), rx.recv())
            .await
            .expect("heartbeat while playing")
            .expect("channel open");
        assert_eq!(name, "party.transport");
        let json: Value = serde_json::from_str(&data).unwrap();
        assert_eq!(json["transport"]["playing"], true);

        // Pause drains its own transport broadcast, then heartbeats stop.
        svc.control(
            &admin_actor(&mom.id),
            &party_id,
            PartyControl::Pause,
            &ctx.stream,
            &ctx.playback,
            &ctx.events,
        )
        .await
        .expect("pause");
        let (name, _) = tokio::time::timeout(Duration::from_secs(1), rx.recv())
            .await
            .expect("pause broadcast")
            .unwrap();
        assert_eq!(name, "party.transport");
        svc.heartbeat_tick(Instant::now()).await;
        assert!(
            tokio::time::timeout(Duration::from_millis(150), rx.recv())
                .await
                .is_err(),
            "a paused party must not heartbeat"
        );

        // Resume → heartbeats return.
        svc.control(
            &admin_actor(&mom.id),
            &party_id,
            PartyControl::Play,
            &ctx.stream,
            &ctx.playback,
            &ctx.events,
        )
        .await
        .expect("play");
        let (name, _) = tokio::time::timeout(Duration::from_secs(1), rx.recv())
            .await
            .expect("play broadcast")
            .unwrap();
        assert_eq!(name, "party.transport");
        svc.heartbeat_tick(Instant::now()).await;
        let (name, data) = tokio::time::timeout(Duration::from_secs(1), rx.recv())
            .await
            .expect("heartbeat after resume")
            .unwrap();
        assert_eq!(name, "party.transport");
        let json: Value = serde_json::from_str(&data).unwrap();
        assert_eq!(json["transport"]["playing"], true);
    }

    #[tokio::test]
    async fn revoked_member_loses_control_and_cannot_reconnect() {
        // A library grant revoked mid-party must strip the member's room
        // powers (control) and their ability to re-arm the seat's liveness
        // (SSE connect) — the HLS serving gate only cuts their segments once
        // they request one, which a revoked member must not be able to
        // paper over by driving the room.
        let ctx = ctx().await;
        let admin = test_support::seed_user(&ctx.handle, "admin", true).await;
        let kid = test_support::seed_user(&ctx.handle, "kid", false).await;
        let (lib, item) = seed_item(&ctx, "/movies/revoke.mkv").await;
        user_library::grant(&ctx.handle, kid.id.clone(), lib.id.clone())
            .await
            .expect("grant");

        let svc = ctx.service(FakeOps::default());
        let party = svc.create(&admin_actor(&admin.id), item).await.unwrap();
        let party_id = party.id;
        svc.join(&ctx.actor(&kid), &party_id)
            .await
            .expect("kid joins");
        svc.start(
            &admin_actor(&admin.id),
            &party_id,
            &ctx.stream,
            &ctx.playback,
            &ctx.events,
        )
        .await
        .expect("start");
        // The kid's seat connects while still entitled.
        assert!(svc.note_connect(&party_id, &kid.id).await);

        user_library::revoke(&ctx.handle, kid.id.clone(), lib.id.clone())
            .await
            .expect("revoke");

        // Control is rejected with a clean lost-access error.
        let err = svc
            .control(
                &ctx.actor(&kid),
                &party_id,
                PartyControl::Pause,
                &ctx.stream,
                &ctx.playback,
                &ctx.events,
            )
            .await
            .unwrap_err();
        assert!(
            matches!(err, PartyError::ParticipantLostAccess(_)),
            "got {err:?}"
        );

        // A fresh SSE connect is refused and evicts the lapsed seat.
        svc.note_disconnect(&party_id, &kid.id).await;
        assert!(!svc.note_connect(&party_id, &kid.id).await);
        let rooms = ctx.registry.rooms.read().await;
        let room = rooms.get(&party_id).unwrap().clone();
        drop(rooms);
        let party = room.lock().await;
        assert!(
            !party.seats.iter().any(|s| s.user_id == kid.id),
            "the lapsed seat was evicted with the refused connect"
        );
        assert_eq!(party.seats.len(), 1, "the admin seat remains");
    }

    #[tokio::test]
    async fn sweep_evicts_a_connected_seat_whose_grant_was_revoked() {
        // The sweep is the room's own cut for a member whose grant is revoked
        // WHILE their SSE stays open (no reconnect, no control — just an
        // entitled-looking connected seat). Eviction happens once the
        // per-seat recheck window passes, and the room survives with the
        // remaining entitled seats.
        let ctx = ctx().await;
        let admin = test_support::seed_user(&ctx.handle, "admin", true).await;
        let kid = test_support::seed_user(&ctx.handle, "kid", false).await;
        let (lib, item) = seed_item(&ctx, "/movies/revoke2.mkv").await;
        user_library::grant(&ctx.handle, kid.id.clone(), lib.id.clone())
            .await
            .expect("grant");

        let svc = ctx.service(FakeOps::default());
        let party = svc.create(&admin_actor(&admin.id), item).await.unwrap();
        let party_id = party.id;
        svc.join(&ctx.actor(&kid), &party_id)
            .await
            .expect("kid joins");
        svc.start(
            &admin_actor(&admin.id),
            &party_id,
            &ctx.stream,
            &ctx.playback,
            &ctx.events,
        )
        .await
        .expect("start");
        // Both seats connect while entitled (their connect-time checks are
        // fresh, so the room survives the sweep's grace pass below).
        assert!(svc.note_connect(&party_id, &admin.id).await);
        assert!(svc.note_connect(&party_id, &kid.id).await);

        user_library::revoke(&ctx.handle, kid.id.clone(), lib.id.clone())
            .await
            .expect("revoke");

        // Within the recheck window the connect-time verdict stands.
        svc.sweep_tick(Instant::now(), &ctx.stream, &ctx.playback, &ctx.events)
            .await;
        {
            let rooms = ctx.registry.rooms.read().await;
            let party = rooms.get(&party_id).unwrap().lock().await;
            assert!(party.seats.iter().any(|s| s.user_id == kid.id));
        }

        // Past the window the sweep re-probes and evicts the lapsed seat;
        // the admin seat stays and the room stays Live.
        let future = Instant::now() + PARTY_ENTITLEMENT_RECHECK + Duration::from_secs(1);
        svc.sweep_tick(future, &ctx.stream, &ctx.playback, &ctx.events)
            .await;
        let rooms = ctx.registry.rooms.read().await;
        let room = rooms.get(&party_id).expect("room survives");
        let party = room.lock().await;
        assert_eq!(party.state, PartyState::Live);
        assert_eq!(party.seats.len(), 1, "only the entitled seat remains");
        assert_eq!(party.seats[0].user_id, admin.id);
    }

    #[tokio::test]
    async fn teardown_ends_the_session_and_prunes_the_party_permit() {
        // Party rooms churn; the per-user transcode-permit map otherwise keeps
        // one entry per party forever. Teardown prunes the party key after
        // ending the session, under the session-op lock (no re-mint can
        // re-acquire the key — the prune race cleanup_expired documents).
        let ctx = ctx().await;
        let alice = test_support::seed_user(&ctx.handle, "alice", true).await;
        let (_lib, item) = seed_item(&ctx, "/movies/prune.mkv").await;

        let ops = FakeOps::default();
        let svc = ctx.service(ops.clone());
        let party = svc.create(&admin_actor(&alice.id), item).await.unwrap();
        let party_id = party.id;
        svc.start(
            &admin_actor(&alice.id),
            &party_id,
            &ctx.stream,
            &ctx.playback,
            &ctx.events,
        )
        .await
        .expect("start");

        svc.leave(&admin_actor(&alice.id), &party_id)
            .await
            .expect("leave");
        assert!(ctx.registry.rooms.read().await.is_empty());

        let calls = ops.calls.lock().unwrap().clone();
        let end_at = calls
            .iter()
            .position(|c| matches!(c, OpsCall::End { .. }))
            .expect("session ended");
        let prune_at = calls
            .iter()
            .position(|c| matches!(c, OpsCall::Prune { party_id: pid } if *pid == party_id))
            .expect("party permit pruned");
        assert!(
            prune_at > end_at,
            "prune follows the end (both under the session-op lock)"
        );
    }

    #[tokio::test]
    async fn list_filters_rooms_by_the_actors_visibility() {
        // The discovery surface's filter is a BATCHED mirror of ensure_visible
        // (one item query + one grant query) — pin its security semantics:
        // an admin sees every room whose item exists, a granted non-admin
        // sees only their own library's rooms, and an ungranted actor sees
        // nothing (no existence leak on the list).
        let ctx = ctx().await;
        let admin = test_support::seed_user(&ctx.handle, "admin", true).await;
        let alice = test_support::seed_user(&ctx.handle, "alice", false).await;
        let lib_a = test_support::seed_library(
            &ctx.handle,
            "ListLibA",
            crate::models::library::LibraryType::Movie,
            "",
        )
        .await;
        let item_a = test_support::seed_media_item(&ctx.handle, &lib_a.id, "/movies/list_a.mkv")
            .await
            .id;
        let lib_b = test_support::seed_library(
            &ctx.handle,
            "ListLibB",
            crate::models::library::LibraryType::Movie,
            "",
        )
        .await;
        let item_b = test_support::seed_media_item(&ctx.handle, &lib_b.id, "/movies/list_b.mkv")
            .await
            .id;
        user_library::grant(&ctx.handle, alice.id.clone(), lib_a.id)
            .await
            .expect("grant");

        let svc = ctx.service(FakeOps::default());
        svc.create(&admin_actor(&admin.id), item_a).await.unwrap();
        svc.create(&admin_actor(&admin.id), item_b).await.unwrap();

        assert_eq!(svc.list(&admin_actor(&admin.id)).await.len(), 2);
        let alice_list = svc.list(&ctx.actor(&alice)).await;
        assert_eq!(alice_list.len(), 1, "only the granted library's room");
        let stranger = test_support::seed_user(&ctx.handle, "stranger", false).await;
        assert!(
            svc.list(&ctx.actor(&stranger)).await.is_empty(),
            "an ungranted actor must not see any room"
        );
    }
}
