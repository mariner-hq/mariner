//! Party registry.

use super::*;

/// Shared room map: `PartyService` mutates rooms, `HlsService` reads
/// membership at serve time (no core-service cycle, plan §5.3).
#[derive(Clone, Default)]
pub struct PartyRegistry {
    pub(super) rooms: Arc<RwLock<HashMap<PartyId, Arc<Mutex<Party>>>>>,
}

impl PartyRegistry {
    /// Drop every in-memory room (R2 startup reconciliation).
    ///
    /// Rooms are ephemeral: they live only in this process and are gone after
    /// a restart. Clearing at boot is the explicit "no stale room survives"
    /// step (a room's HLS session and transport state died with the previous
    /// process too). Returns the number of rooms dropped; boot-only.
    pub async fn clear(&self) -> usize {
        let mut rooms = self.rooms.write().await;
        let dropped = rooms.len();
        rooms.clear();
        dropped
    }

    /// Whether the room currently exists — the HLS session task's idle-arm
    /// liveness probe: a party-owned session is reaped only once its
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
    /// consults this: a PAUSED room's suspended transcode must stay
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
