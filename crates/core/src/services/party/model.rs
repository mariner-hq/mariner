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
    /// The viewer profile's avatar key, snapshot at join.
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
    pub(super) fn connected(&self) -> bool {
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

    pub(super) fn recompute_base(&mut self, now: Instant) {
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
    pub(super) chat_seq: u64,
    /// Room-chat ring buffer (bounded — [`PARTY_CHAT_RING_CAPACITY`]); the
    /// detail view exposes it as `recent_chat` for backfill.
    pub chat: VecDeque<PartyChatMessage>,
    /// Last send time per member — the anti-flood cooldown clock (see
    /// [`PARTY_CHAT_TEXT_COOLDOWN`]/[`PARTY_CHAT_REACTION_COOLDOWN`]).
    pub(super) chat_cooldowns: HashMap<UserId, Instant>,
    /// Per-party async lock serializing every shared-session replacement
    /// (Start, control-driven re-mints, the sweep's crash recovery, and
    /// teardown) across their ops awaits — see `session_op`. The party has
    /// ONE authoritative session; two concurrent re-mints must never both
    /// end the old session and mint over each other.
    pub(super) session_op: Arc<Mutex<()>>,
    pub created_at: Instant,
    pub(super) tx: broadcast::Sender<(String, String)>,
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
