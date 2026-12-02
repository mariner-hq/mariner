//! Party service.

use super::*;

/// Party use cases. Cheap to clone (pool + registry + ops are all Arc).
#[derive(Clone)]
pub struct PartyService {
    pub(super) pool: SqlitePool,
    pub(super) registry: PartyRegistry,
    pub(super) ops: Arc<dyn PartySessionOps>,
    /// Presence-only lifecycle events on the viewer-scoped
    /// `/api/v1/events` stream: `party.created` on create, `party.ended` on
    /// every room removal. Discovery is for non-members — members have the
    /// per-party room channel — so the payloads carry party id/state only,
    /// never item identity or transport. `None` (default: tests, embedded
    /// use) disables the events.
    pub(super) presence: Option<tokio::sync::broadcast::Sender<EventEnvelope>>,
    /// Per-member chat cooldowns. Production uses the constants; the party
    /// tests override them with a long value so the "too fast" throttle
    /// assertion cannot race a slow or loaded runner.
    pub(super) chat_text_cooldown: Duration,
    pub(super) chat_reaction_cooldown: Duration,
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
            chat_text_cooldown: PARTY_CHAT_TEXT_COOLDOWN,
            chat_reaction_cooldown: PARTY_CHAT_REACTION_COOLDOWN,
        }
    }

    /// Override the per-member chat cooldowns. Tests pass a long value so the
    /// `429` throttle assertion is deterministic instead of depending on how
    /// fast the runner gets between two HTTP requests.
    pub fn with_chat_cooldowns(mut self, text: Duration, reaction: Duration) -> Self {
        self.chat_text_cooldown = text;
        self.chat_reaction_cooldown = reaction;
        self
    }

    pub fn with_session_ops(mut self, ops: impl PartySessionOps + 'static) -> Self {
        self.ops = Arc::new(ops);
        self
    }

    /// Publish presence events onto the given broadcast channel (the same
    /// `EventEnvelope` shape the room channel and the viewer SSE fan-out
    /// use). The binary wires the AppState `event_broadcast` sender here;
    /// tests can wire a private channel and observe the events.
    pub fn with_presence_events(
        mut self,
        tx: tokio::sync::broadcast::Sender<EventEnvelope>,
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
            // lobby no longer arm it, so an away/limbo seat never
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
        let _ = party.tx.send(EventEnvelope::new(
            name,
            EventAudience::Party(party.id.clone()),
            payload,
        ));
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

    /// Presence payload for the VIEWER-scoped `/api/v1/events` stream — party
    /// id / state only. It deliberately omits `item_id`: non-members may
    /// receive this event without holding a grant for the item, and the
    /// grant-filtered party list remains the only source of item identity
    /// (S5). Members get their state over the per-party room channel, so
    /// transport never travels here either (design §5).
    fn presence_payload(event: &'static str, party: &Party) -> String {
        serde_json::to_string(&json!({
            "event": event,
            "party_id": party.id.to_string(),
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
        let _ = tx.send(EventEnvelope::new(
            event,
            EventAudience::Authenticated,
            payload,
        ));
    }

    // -- Access ---------------------------------------------------------------

    /// The shared single-item gate: exists + not missing + grant +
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
    /// context — `13 Reasons Why (S1E1): Tape 1, Side A` — so the nav list,
    /// the lobby and the player never show a bare episode title with no show
    /// or season. The episode name rides the metadata row when one exists (no
    /// provider-title file-stem fallback is composed in — that would read
    /// `Show (S1E1): 13 Reasons Why S01E01`); the label degrades to `Show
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
            match mariner_db::models::profile::find_by_user_id(&self.pool, user_id.clone()).await {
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
                    Some(EventEnvelope::new(
                        "party.ended",
                        EventAudience::Authenticated,
                        payload,
                    ))
                }
                None => None,
            }
        } else {
            None
        };
        self.registry.rooms.write().await.remove(party_id);
        if let (Some(tx), Some(envelope)) = (&self.presence, presence) {
            let _ = tx.send(envelope);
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
    // (gauntlet M8: no such allowance exists — the stream routes'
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
    /// room for the same item (: two people clicking "watch together"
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
            PartyChatKind::Text => self.chat_text_cooldown,
            PartyChatKind::Reaction => self.chat_reaction_cooldown,
        };
        let now = Instant::now();
        if let Some(last) = party.chat_cooldowns.get(&actor.user_id)
            && now.duration_since(*last) < cooldown
        {
            return Err(PartyError::ChatThrottled);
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
    ) -> Option<broadcast::Receiver<EventEnvelope>> {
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
                // over (1S — the party ends by presence, never by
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
