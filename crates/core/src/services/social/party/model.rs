//! Party model.

use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PartyState {
    /// Ready gate open — seats join, mark ready, wait for Start.
    Lobby,
    /// Playback running; the server owns the timeline.
    Live,
}

/// A transport control intent from a participant (last writer wins).
#[derive(Debug, Clone, PartialEq)]
pub enum PartyControl {
    Play,
    Pause,
    Seek {
        position: f64,
    },
    /// Select (or clear) the embedded bitmap subtitle track burned into the
    /// shared HLS stream. Any participant may set it; the change re-mints the
    /// shared session at the current room position.
    SetSubtitle {
        track_id: Option<SubtitleId>,
    },
}

/// A chat entry is a text message or a reaction emoji; a reaction also lands
/// as a chat line, with the animation as garnish and the feed as the record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PartyChatKind {
    Text,
    Reaction,
}

/// One room-chat message, throw-away by design: it lives in the room's ring
/// and dies with the party. `id` is the room's monotonic order source, since
/// wall clocks differ and SSE arrival order is per-connection.
#[derive(Debug, Clone, Serialize)]
pub struct PartyChatMessage {
    pub id: u64,
    pub kind: PartyChatKind,
    pub user_id: UserId,
    /// Seat-snapshot display name at send time.
    pub display_name: String,
    /// Seat-snapshot avatar key at send time.
    pub avatar_key: Option<String>,
    /// The text body, or the reaction emoji (whitelisted).
    pub body: String,
}

/// One seat = one user. A user holds at most one seat per party.
#[derive(Clone)]
pub struct Seat {
    pub(super) history: Arc<playback::SeatHistory>,
    /// Only the seated viewer owns this lifetime, never a delayed callback.
    pub(super) membership: Arc<()>,
    pub user_id: UserId,
    /// Viewer entitlement snapshot at create/join for server-side playback
    /// status writes. Deliberately bounded staleness: reconnect and the sweep
    /// re-validate current access and evict lapsed seats, but the snapshot is
    /// not refreshed mid-party (it only gates the seat's own status writes).
    pub is_admin: bool,
    pub restriction: Option<ContentRestriction>,
    /// Snapshot at join; a mid-party rename shows stale here until the next
    /// detail fetch (display-only, accepted).
    pub display_name: String,
    /// The viewer profile's avatar key, snapshot at join.
    pub avatar_key: Option<String>,
    pub ready: bool,
    /// Live party-SSE connections for this user; connected while > 0. The SSE
    /// route owns this counter.
    pub connections: u32,
    /// Grace clock: set when connections drop to 0 or at join, cleared on
    /// connect; the sweep evicts once it is older than the disconnect grace.
    pub away_since: Option<Instant>,
    /// When the sweep last re-validated this seat's access — the throttle clock
    /// for the entitlement pass, also advanced by a successful connect check.
    pub last_entitlement_check: Option<Instant>,
}

impl Seat {
    pub(super) fn connected(&self) -> bool {
        self.connections > 0
    }
}

/// The shared session's playback timeline — the server clock.
pub struct PartySession {
    /// The shared HLS session id (segments any participant may fetch).
    pub session_id: String,
    /// Media-time window anchor: media time 0 is this content position;
    /// re-mints move it.
    pub session_start_seconds: f64,
    /// Ladder tier names (the quality selector's option labels).
    pub tier_names: Vec<String>,
    /// Embedded bitmap subtitle track burned into the shared stream, if any.
    pub subtitle_track_id: Option<SubtitleId>,
    pub playing: bool,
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

    pub(super) fn recompute_base(&mut self, now: Instant) {
        self.base_seconds = self.position_at(now);
        self.base_timestamp = now;
    }
}

/// A party room. All mutation goes through `Arc<Mutex<Party>>` in the
/// registry; the broadcast sender lives here so changes reach exactly this
/// room's subscribers.
pub struct Party {
    pub id: PartyId,
    pub item_id: ItemId,
    /// Snapshot at create; a metadata rename mid-party is not re-fetched per
    /// event.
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
    /// Party-selected embedded bitmap subtitle track burned into the shared
    /// stream (mirrored on the live session). Carried across re-mints.
    pub subtitle_track_id: Option<SubtitleId>,
    /// The member whose identity mints/ends the shared session, for internal
    /// teardown only. Serving is member-scoped and the permit is party-keyed,
    /// so ownership is not transferred on departure.
    pub hls_owner: Option<UserId>,
    /// The owner's identity snapshot at first mint, reused for re-mints; PIN
    /// overrides are per-device and not re-evaluated mid-party.
    pub hls_owner_is_admin: bool,
    pub hls_owner_restriction: Option<ContentRestriction>,
    /// Consecutive failed re-mints, reset on success; past the ceiling the
    /// party ends `stream_failed`.
    pub mint_failures: u32,
    /// Monotonic per-room message counter — the chat's single order source.
    pub(super) chat_seq: u64,
    /// Bounded room-chat ring; the detail view exposes it as `recent_chat`.
    pub chat: VecDeque<PartyChatMessage>,
    /// Last send time per member — the anti-flood cooldown clock.
    pub(super) chat_cooldowns: HashMap<UserId, Instant>,
    /// Serializes every shared-session replacement (Start, re-mints, crash
    /// recovery, teardown) across its ops awaits: the party has one
    /// authoritative session, and two concurrent re-mints must never mint over
    /// each other.
    pub(super) session_op: Arc<Mutex<()>>,
    /// Last periodic party-clock status checkpoint (the 1 Hz heartbeat drives
    /// the ~10 s cadence).
    pub(super) last_playback_checkpoint: Option<Instant>,
    pub created_at: Instant,
    pub(super) tx: broadcast::Sender<EventEnvelope>,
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
    pub subtitle_track_id: Option<SubtitleId>,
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
    /// Recent chat ring for (re)joining members; the player renders it, the
    /// lobby ignores it.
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
