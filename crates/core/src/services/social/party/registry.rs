//! Party registry.

use super::*;

/// Shared room map: `PartyService` mutates rooms while `HlsService` reads
/// membership at serve time, avoiding a service cycle.
#[derive(Clone, Default)]
pub struct PartyRegistry {
    pub(super) rooms: Arc<RwLock<HashMap<PartyId, Arc<Mutex<Party>>>>>,
}

impl PartyRegistry {
    /// Drop every in-memory room at startup. Rooms are ephemeral, so clearing
    /// at boot is the explicit "no stale room survives" step; returns the count.
    pub async fn clear(&self) -> usize {
        let mut rooms = self.rooms.write().await;
        let dropped = rooms.len();
        rooms.clear();
        dropped
    }

    /// Whether the room exists — the HLS idle-arm probe: a party-owned session
    /// is reaped only once its room is gone, because presence supersedes the
    /// idle watchdog for the session's life.
    pub async fn room_exists(&self, party_id: &PartyId) -> bool {
        self.rooms.read().await.contains_key(party_id)
    }

    /// Whether the user holds a seat — the HLS serving gate's membership check
    /// for party-owned sessions.
    pub async fn contains_participant(&self, party_id: &PartyId, user_id: &UserId) -> bool {
        let rooms = self.rooms.read().await;
        let Some(room) = rooms.get(party_id) else {
            return false;
        };
        let party = room.lock().await;
        party.seats.iter().any(|s| &s.user_id == user_id)
    }

    /// `Some(playing)` for a Live room with a session, `None` for a Lobby or
    /// gone room. The HLS pause watchdog consults this so a paused room's
    /// transcode stays suspended even when segment requests arrive.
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
    /// Drop the party-keyed transcode permit; called by teardown only, under
    /// the session-op lock.
    fn prune_party_permit<'a>(&'a self, party_id: &'a PartyId) -> BoxFuture<'a, ()>;
}
