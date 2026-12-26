//! Party service.

use super::*;

/// Party use cases. Cheap to clone (pool + registry + ops are all Arc).
#[derive(Clone)]
pub struct PartyService {
    pub(super) pool: SqlitePool,
    pub(super) registry: PartyRegistry,
    pub(super) ops: Arc<dyn PartySessionOps>,
    /// Presence-only lifecycle events on the viewer-scoped feed: `party.created`
    /// on create and `party.ended` on removal, carrying party id/state only.
    pub(super) presence: Option<tokio::sync::broadcast::Sender<EventEnvelope>>,
    /// Per-member chat cooldowns; tests override them with a long value so the
    /// throttle assertion cannot race a loaded runner.
    pub(super) chat_text_cooldown: Duration,
    pub(super) chat_reaction_cooldown: Duration,
}

/// What a transport control requested that needs the session-op lock: a far
/// seek re-mints at the target, a subtitle change re-mints at the current room
/// position with the selected burn-in track.
enum ControlRemint {
    Seek(f64),
    Subtitle { track_id: Option<SubtitleId> },
}

impl PartyService {
    /// Create a party service; the default ops wrap a default `HlsService`, and
    /// the binary/tests override via `with_session_ops`.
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

    /// Override the chat cooldowns; tests pass a long value so the 429 assertion
    /// is deterministic.
    pub fn with_chat_cooldowns(mut self, text: Duration, reaction: Duration) -> Self {
        self.chat_text_cooldown = text;
        self.chat_reaction_cooldown = reaction;
        self
    }

    pub fn with_session_ops(mut self, ops: impl PartySessionOps + 'static) -> Self {
        self.ops = Arc::new(ops);
        self
    }

    /// Wire the broadcast channel presence events publish to; tests can observe it.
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
                subtitle_track_id: session.subtitle_track_id.clone(),
            }),
        })
    }

    /// The seat stack as a view, shared by the full party view and the
    /// `party.updated` payload (which needs only the seats).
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
            // "Watching" means connected seats only — a seat is connected while
            // its player's room SSE is open, so a lobby viewer never inflates it.
            seat_count: party.seats.iter().filter(|s| s.connected()).count(),
            created_by_name: party.created_by_name.clone(),
            created_by_avatar_key: party.created_by_avatar_key.clone(),
        }
    }

    /// Push one room event; the name rides alongside the payload, which embeds
    /// it too so clients can key off either.
    fn broadcast(party: &Party, name: &'static str, payload: Value) {
        // No receivers: skip serialization and send entirely.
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

    /// Presence payload for the viewer feed — party id/state only, deliberately
    /// omitting item_id because non-members may not hold a grant. Members get
    /// transport over the room channel, so it never travels here.
    fn presence_payload(event: &'static str, party: &Party) -> String {
        serde_json::to_string(&json!({
            "event": event,
            "party_id": party.id.to_string(),
            "state": party.state,
        }))
        .unwrap_or_else(|_| "{}".into())
    }

    /// Send one presence event (no-op without a channel); a full channel or zero
    /// receivers drops it, and the web poll is the backstop.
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

    /// The shared single-item gate: exists, not missing, granted, and not
    /// restricted — the same semantics as the stream routes, with a 404 for
    /// missing/ungranted items so existence never leaks.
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

    /// The lobby/discovery label snapshotted at create: movies keep their plain
    /// title, while a TV episode carries its show and season context so no
    /// surface shows a bare episode title. Missing season/show rows fall back to
    /// the plain title rather than blocking a party.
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

    /// The one entitlement rule for room membership and powers: rebuild the
    /// member's admin/rating from their current DB row and re-run the item gate.
    /// Only durable rows count — a PIN override is per-device and cannot govern
    /// a shared room.
    async fn seat_still_entitled(
        &self,
        item: &MediaItem,
        user_id: &UserId,
    ) -> Result<(), PartyError> {
        let row = match user::find_by_id(&self.pool, user_id.clone()).await {
            Ok(row) => row,
            // A deleted account is a clean denial, not a transient DB problem:
            // otherwise the ghost seat rides the fail-open path forever.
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

    /// Whether a check failure is a transient DB problem the sweep must not
    /// mass-evict over.
    fn entitlement_check_transient(err: &PartyError) -> bool {
        matches!(err, PartyError::Database(_) | PartyError::Internal(_))
    }

    /// Remove a seat and broadcast the change, tearing the room down if it was
    /// the last; the connect gate shares this with `leave`.
    async fn drop_seat(
        &self,
        party_id: &PartyId,
        user_id: &UserId,
        history: &Arc<playback::SeatHistory>,
        playback: &PlaybackService,
    ) {
        let room = match self.room(party_id).await {
            Ok(room) => room,
            Err(_) => return,
        };
        let empty = {
            let mut party = room.lock().await;
            let before = party.seats.len();
            party.seats.retain(|s| !Arc::ptr_eq(&s.history, history));
            if party.seats.len() != before {
                // The seat's bookkeeping dies with it, including the anti-flood
                // clock, so a fast re-join is never throttled by a ghost entry.
                party.chat_cooldowns.remove(user_id);
                let now = Instant::now();
                Self::broadcast(&party, "party.updated", Self::updated_payload(&party, now));
            }
            party.seats.is_empty()
        };
        if empty {
            self.teardown(party_id, playback).await;
        }
    }

    // -- Room plumbing ----------------------------------------------------------

    pub(super) async fn room(&self, party_id: &PartyId) -> Result<Arc<Mutex<Party>>, PartyError> {
        let rooms = self.registry.rooms.read().await;
        rooms
            .get(party_id)
            .cloned()
            .ok_or_else(|| PartyError::PartyNotFound(party_id.to_string()))
    }

    /// The party's session-operation lock: every flow that ends or mints the
    /// shared session holds it across the ops awaits. That keeps the one-session
    /// invariant — concurrent re-mints cannot mint over each other, and a
    /// teardown cannot land between a re-mint's end and its apply.
    async fn session_op(&self, room: &Arc<Mutex<Party>>) -> Arc<Mutex<()>> {
        room.lock().await.session_op.clone()
    }

    async fn remove(&self, party_id: &PartyId) {
        // Snapshot the presence payload before removal; it announces the disappearance.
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

    /// Rooms where the user holds a seat — the per-user active bound. Best-effort
    /// at join; the registry write-lock check in `create` is the strict gate.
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

    /// End the shared session if live, then drop the room. Serialized against
    /// in-flight re-mints via the session-op lock, so it ends the session the
    /// room currently has and cannot orphan a mid-flight mint.
    async fn teardown(&self, party_id: &PartyId, playback: &PlaybackService) {
        let Ok(room) = self.room(party_id).await else {
            return;
        };
        let op = self.session_op(&room).await;
        let _guard = op.lock().await;
        let (spec, snapshots) = {
            let room = self.room(party_id).await.ok();
            let Some(room) = room.as_ref() else {
                return;
            };
            let party = room.lock().await;
            let session_id = party.session.as_ref().map(|s| s.session_id.clone());
            let owner = party.hls_owner.clone();
            let is_admin = party.hls_owner_is_admin;
            let snapshots = Self::connected_playback_snapshots(&party, Instant::now());
            (
                session_id
                    .zip(owner)
                    .map(|(sid, owner)| (sid, owner, is_admin)),
                snapshots,
            )
        };
        // Snapshot connected participants before the room and session vanish
        // (e.g. a failed re-mint ends a live room with seats still present).
        Self::record_playback(playback, snapshots).await;
        if let Some((session_id, owner, is_admin)) = spec {
            let _ = self.ops.end_session(&session_id, &owner, is_admin).await;
            // Party rooms churn; drop the party-keyed permit entry after ending
            // the session. Safe here because the op lock means no re-mint can
            // re-acquire it after this point.
            self.ops.prune_party_permit(party_id).await;
        }
        self.remove(party_id).await;
    }

    /// Snapshot what a mint needs under the lock; the caller applies it after the
    /// ops await.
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
            subtitle_track_id: party.subtitle_track_id.clone(),
        })
    }

    /// Mint (or re-mint) the shared session and apply it to the room, running
    /// the ops without the room lock. Transport state is read at apply time
    /// because a play/pause during the mint mutates the current session and a
    /// stale snapshot would overwrite it.
    async fn apply_mint(
        &self,
        party_id: &PartyId,
        start_seconds: f64,
        stream: &StreamService,
        playback: &PlaybackService,
        events: &EventBus,
    ) -> Result<(), PartyError> {
        let spec = self.mint_spec(party_id).await?;
        // Cap the anchor so the session leaves content: a re-mint in the final
        // second produces no segments and stalls every member. The first mint
        // starts at 0.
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
            // The room ended while we minted — end the orphan so it releases the slot.
            drop(party);
            let _ = self
                .ops
                .end_session(&started.info.session_id, &spec.owner, spec.owner_is_admin)
                .await;
            return Err(PartyError::PartyEnded);
        }
        // Read transport state from the current session: a control during the
        // ops await must not be overwritten by a pre-await snapshot.
        let (playing, paused_by) = party
            .session
            .as_ref()
            .map(|s| (s.playing, s.paused_by.clone()))
            .unwrap_or((true, None));
        let mut party = party;
        let now = Instant::now();
        party.duration_seconds = started.duration_seconds;
        party.mint_failures = 0;
        party.subtitle_track_id = spec.subtitle_track_id.clone();
        party.session = Some(PartySession {
            session_id: started.info.session_id.clone(),
            session_start_seconds: started.start_seconds,
            tier_names: started
                .info
                .tiers
                .iter()
                .map(|t| t.name.to_string())
                .collect(),
            subtitle_track_id: spec.subtitle_track_id.clone(),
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

    /// Create a party in Lobby state, or return the existing room for the same
    /// item so two would-be creators end in one room. No HLS session is minted
    /// until Start, so an open lobby holds no slot.
    pub async fn create(
        &self,
        actor: &PartyActor,
        item_id: ItemId,
    ) -> Result<PartyView, PartyError> {
        // Visibility comes before the kind gate: rejecting a hidden music item
        // as un-watchable would turn create into a hidden-library kind oracle.
        let item = media_item::find_by_id(&self.pool, item_id.clone()).await?;
        self.ensure_visible(
            &item,
            actor.is_admin,
            &actor.user_id,
            actor.restriction.as_ref(),
        )
        .await?;
        if item.album_id.is_some() {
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
                history: Arc::default(),
                membership: Arc::default(),
                user_id: actor.user_id.clone(),
                is_admin: actor.is_admin,
                restriction: actor.restriction.clone(),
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
            subtitle_track_id: None,
            hls_owner: None,
            hls_owner_is_admin: actor.is_admin,
            hls_owner_restriction: actor.restriction.clone(),
            mint_failures: 0,
            chat_seq: 0,
            chat: VecDeque::new(),
            chat_cooldowns: HashMap::new(),
            session_op: Arc::new(Mutex::new(())),
            last_playback_checkpoint: None,
            created_at: Instant::now(),
            tx,
        }));
        // Check-and-insert under one write lock: the room cap and one-room-per-
        // item invariant must hold under concurrent creators. Existing rooms are
        // returned before the cap is consulted.
        {
            let mut rooms = self.registry.rooms.write().await;
            // Never dedupe onto an empty room that is mid-teardown: the
            // creator's join would race the removal. Insert a fresh one instead.
            let mut my_seats = 0usize;
            for existing in rooms.values() {
                let party = existing.lock().await;
                if party.item_id == item_id && !party.seats.is_empty() {
                    let mut view = Self::view(&party, Instant::now());
                    if !party.seats.iter().any(|s| s.user_id == actor.user_id) {
                        // A dedupe return is not a seat grant, so the chat ring
                        // is seat-gated exactly as `get` does — the caller never
                        // gets a conversation they are not in.
                        view.recent_chat = Vec::new();
                    }
                    return Ok(view);
                }
                if party.seats.iter().any(|s| s.user_id == actor.user_id) {
                    my_seats += 1;
                }
            }
            // The insert seats the creator, so it must not push them past the
            // per-user cap; one user cannot fill the registry alone.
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
        // A new room appeared for non-members; the creator already has the detail.
        self.send_presence(&room, "party.created").await;
        Ok(view)
    }

    /// Parties the actor may join — those whose item they can see, filtered
    /// server-side.
    pub async fn list(&self, actor: &PartyActor) -> Vec<PartySummary> {
        // Snapshot the rooms, then filter visibility in batched DB passes (one
        // item query, one grant query) instead of an N+1 per room; the registry
        // is capped so the batch is bounded.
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
                // The DB is unreachable — list nothing rather than a half-verified registry.
                Err(_) => return Vec::new(),
            };
        // The actor's granted libraries, fetched once so the per-room gate is a
        // set lookup; admins are granted everything.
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
            // Re-resolve at summary time: the room may have been torn down since
            // the snapshot.
            let Ok(room) = self.room(&party_id).await else {
                continue;
            };
            let party = room.lock().await;
            summaries.push(Self::summary(&party));
        }
        summaries.sort_by(|a, b| a.created_by_name.cmp(&b.created_by_name));
        summaries
    }

    /// Party detail for anyone who can see the item — the lobby is a view. Room
    /// chat is seat-gated, so a non-member never reads the members' messages.
    pub async fn get(
        &self,
        actor: &PartyActor,
        party_id: &PartyId,
    ) -> Result<PartyView, PartyError> {
        // Lock, snapshot, unlock, DB, re-lock: holding the room mutex across a
        // DB await would stall every SSE connect/disconnect and control.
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
            // A seat is the chat's admission ticket: a viewer who has not joined
            // sees the room, never its messages.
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
        // Snapshot the item, run the DB admission check lock-free, then re-lock
        // to seat, re-validating because a concurrent join may have filled the
        // room. Admission uses the durable row so a seat is not granted and then
        // instantly evicted by the connect gate.
        let room = self.room(party_id).await?;
        let item_id = room.lock().await.item_id.clone();
        drop(room);
        let item = media_item::find_by_id(&self.pool, item_id).await?;
        self.seat_still_entitled(&item, &actor.user_id).await?;
        let room = self.room(party_id).await?;
        // Per-user active-room bound, checked before this seat is added; create
        // is the strict gate and the room caps bound the residual race.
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
            history: Arc::default(),
            membership: Arc::default(),
            user_id: actor.user_id.clone(),
            is_admin: actor.is_admin,
            restriction: actor.restriction.clone(),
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

    /// Leave the party. Removing the last seat tears the room down immediately,
    /// releasing the transcode slot instead of waiting for the sweep.
    pub async fn leave(
        &self,
        actor: &PartyActor,
        party_id: &PartyId,
        playback: &PlaybackService,
    ) -> Result<(), PartyError> {
        let room = self.room(party_id).await?;
        let (empty, snapshot) = {
            let mut party = room.lock().await;
            let idx = party
                .seats
                .iter()
                .position(|s| s.user_id == actor.user_id)
                .ok_or(PartyError::NotAParticipant)?;
            let now = Instant::now();
            let snapshot = Self::seat_playback_snapshot(&party, &party.seats[idx], now);
            party.seats.remove(idx);
            Self::broadcast(&party, "party.updated", Self::updated_payload(&party, now));
            (party.seats.is_empty(), snapshot)
        };
        // Snapshot was captured before removal at the latest party time; write
        // it before a last-seat teardown removes the room.
        if let Some(snapshot) = snapshot {
            Self::record_playback(playback, vec![snapshot]).await;
        }
        if empty {
            self.teardown(party_id, playback).await;
        }
        Ok(())
    }

    /// Start playback: re-check every seat's access, mint the shared session,
    /// and flip Lobby to Live. Any participant may start and becomes the owner.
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
        // Phase 2 (DB, no room lock): re-check every seat's durable access; PIN
        // overrides are per-device and deliberately not modeled here.
        let item = {
            let room = self.room(party_id).await?;
            let party = room.lock().await;
            let item_id = party.item_id.clone();
            drop(party);
            media_item::find_by_id(&self.pool, item_id).await?
        };
        for (uid, name) in seats {
            // Use the one entitlement predicate, attaching the seat's name to a
            // clean denial; a transient DB problem propagates so the starter can
            // retry.
            match self.seat_still_entitled(&item, &uid).await {
                Ok(()) => {}
                Err(e) => {
                    tracing::debug!(party_id = %party_id, user_id = %uid, error = %e, "start blocked: participant lost access");
                    return Err(match e {
                        // Clean denials read as lost access; a transient DB
                        // problem propagates as-is rather than a misleading verdict.
                        PartyError::ParticipantLostAccess(_) | PartyError::ItemUnavailable(_) => {
                            PartyError::ParticipantLostAccess(name)
                        }
                        other => other,
                    });
                }
            }
        }
        // Phase 3+4: serialize against teardown via the session-op lock, or a
        // teardown between the mint and the re-lock would orphan a live session.
        let op = {
            let room = self.room(party_id).await?;
            self.session_op(&room).await
        };
        let _guard = op.lock().await;
        // Re-check under the op lock before minting: a teardown may have removed
        // the room while the DB checks ran, and a concurrent Start that won shows
        // as AlreadyStarted so no session is minted and immediately ended.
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
            // Start always mints at 0; no duration is known, so the runway cap
            // is a no-op.
            duration_seconds: 0.0,
            subtitle_track_id: None,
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
        let mut party = match Self::prepare_live(&room, playback, started.duration_seconds).await {
            Ok(party) => party,
            Err(error) => {
                let _ = self
                    .ops
                    .end_session(&started.info.session_id, &spec.owner, spec.owner_is_admin)
                    .await;
                return Err(error);
            }
        };
        let now = Instant::now();
        party.state = PartyState::Live;
        party.duration_seconds = started.duration_seconds;
        party.hls_owner = Some(spec.owner.clone());
        party.hls_owner_is_admin = spec.owner_is_admin;
        party.hls_owner_restriction = spec.owner_restriction.clone();
        party.mint_failures = 0;
        party.subtitle_track_id = spec.subtitle_track_id.clone();
        party.session = Some(PartySession {
            session_id: started.info.session_id.clone(),
            session_start_seconds: started.start_seconds,
            tier_names: started
                .info
                .tiers
                .iter()
                .map(|t| t.name.to_string())
                .collect(),
            subtitle_track_id: spec.subtitle_track_id.clone(),
            playing: true,
            base_seconds: 0.0,
            base_timestamp: now,
            paused_by: None,
        });
        party.last_playback_checkpoint = Some(now);
        let view = Self::view(&party, now);
        Self::broadcast(
            &party,
            "party.live",
            json!({
                "event": "party.live",
                "transport": Self::transport_view(&party, now),
            }),
        );
        let snapshots = Self::connected_playback_snapshots(&party, now);
        drop(party);
        Self::begin_playback(playback, snapshots).await;
        Ok(view)
    }

    /// A party burn-in selection must be an embedded PGS/DVD track of the
    /// room's item; reject anything else before touching the live session.
    async fn validate_burn_track(
        &self,
        item_id: &ItemId,
        track_id: &SubtitleId,
    ) -> Result<(), PartyError> {
        let track = mariner_db::models::subtitle::find_by_id_and_item(
            &self.pool,
            track_id.clone(),
            item_id.clone(),
        )
        .await?
        .ok_or_else(|| PartyError::SubtitleTrackNotFound(track_id.to_string()))?;
        if !mariner_types::subtitle::is_burnable_bitmap(
            track.source.as_str(),
            &track.format,
            track.track_index,
        ) {
            return Err(PartyError::SubtitleUnsupported(track.format));
        }
        Ok(())
    }

    /// Transport control, last writer wins: apply to the server timeline and
    /// broadcast; every client, the actor included, applies the echo. A seek
    /// outside the session window re-mints at the target.
    pub async fn control(
        &self,
        actor: &PartyActor,
        party_id: &PartyId,
        control: PartyControl,
        stream: &StreamService,
        playback: &PlaybackService,
        events: &EventBus,
    ) -> Result<(), PartyError> {
        // Re-validate the participant's ongoing access on every control, so a
        // revoked grant does not leave room powers behind. A clean denial rejects
        // the control; a transient DB problem fails open so a blip cannot freeze
        // a live room.
        let item_id = {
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
                let verdict = match media_item::find_by_id(&self.pool, item_id.clone()).await {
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
            item_id
        };
        if let PartyControl::SetSubtitle {
            track_id: Some(track_id),
        } = &control
        {
            self.validate_burn_track(&item_id, track_id).await?;
        }
        // Progress writes follow user-intent transitions (pause/seek), never the
        // play echo or periodic heartbeat noise.
        let is_progress_transition =
            matches!(&control, PartyControl::Pause | PartyControl::Seek { .. });
        // Locked fast path: play/pause and in-window seeks never await the ops.
        let remint: Option<ControlRemint> = {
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
                            // A target in the window but before the session start
                            // has no encoded content; clamp up to the window start
                            // so the anchor is playable and media-time mapping
                            // never goes negative.
                            session.base_seconds = target.max(session_start);
                        }
                        Self::broadcast(
                            &party,
                            "party.transport",
                            Self::transport_payload(&party, now),
                        );
                        None
                    } else {
                        Some(ControlRemint::Seek(target))
                    }
                }
                PartyControl::SetSubtitle { track_id } => {
                    let session = party.session.as_ref().ok_or(PartyError::PartyEnded)?;
                    if session.subtitle_track_id == track_id {
                        None
                    } else {
                        Some(ControlRemint::Subtitle { track_id })
                    }
                }
            }
        };
        if let Some(remint) = remint {
            // Serialize replacement: another control may have re-anchored the
            // window or changed the subtitle while this one waited, so re-evaluate
            // under the session-op lock.
            let op = {
                let room = self.room(party_id).await?;
                self.session_op(&room).await
            };
            let _guard = op.lock().await;
            match remint {
                ControlRemint::Seek(target) => {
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
                            // The window moved under us — this is now a plain timeline update.
                            session.recompute_base(now);
                            // Clamp up to the window start, same as the fast path.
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
                        // End the old session first or its slot deadlocks the new mint;
                        // already-gone is fine.
                        let spec = self.mint_spec(party_id).await?;
                        let _ = self
                            .ops
                            .end_session(&old_session, &spec.owner, spec.owner_is_admin)
                            .await;
                        self.apply_mint(party_id, target, stream, playback, events)
                            .await?;
                    }
                }
                ControlRemint::Subtitle { track_id } => {
                    let (old_session, target, previous_selected) = {
                        let room = self.room(party_id).await?;
                        let mut party = room.lock().await;
                        if party.state != PartyState::Live {
                            return Err(PartyError::PartyEnded);
                        }
                        if !party.seats.iter().any(|s| s.user_id == actor.user_id) {
                            return Err(PartyError::NotAParticipant);
                        }
                        let now = Instant::now();
                        let session = party.session.as_ref().ok_or(PartyError::PartyEnded)?;
                        if session.subtitle_track_id == track_id {
                            return Ok(());
                        }
                        let position_now = session.position_at(now);
                        let target = if party.duration_seconds > 0.0 {
                            position_now.clamp(
                                0.0,
                                (party.duration_seconds - PARTY_MINT_END_RUNWAY_S).max(0.0),
                            )
                        } else {
                            position_now.max(0.0)
                        };
                        let old_session = session.session_id.clone();
                        let previous = party.subtitle_track_id.clone();
                        party.subtitle_track_id = track_id;
                        (old_session, target, previous)
                    };
                    let applied: Result<(), PartyError> = async {
                        let spec = self.mint_spec(party_id).await?;
                        let _ = self
                            .ops
                            .end_session(&old_session, &spec.owner, spec.owner_is_admin)
                            .await;
                        self.apply_mint(party_id, target, stream, playback, events)
                            .await
                    }
                    .await;
                    if let Err(error) = applied {
                        // Restore the previous selection so crash recovery re-mints
                        // the track the room was actually using.
                        if let Ok(room) = self.room(party_id).await {
                            let mut party = room.lock().await;
                            party.subtitle_track_id = previous_selected;
                        }
                        return Err(error);
                    }
                }
            }
        }
        if is_progress_transition {
            self.record_connected_progress(party_id, playback).await;
        }
        Ok(())
    }

    /// A chat text message or reaction from a seated participant in a Live room.
    /// Chat is throw-away by design and has no per-message entitlement probe: it
    /// is low-stakes and cooldown-throttled, and a revoked member is cut at the
    /// connect/sweep boundaries within the grace.
    pub async fn send_chat(
        &self,
        actor: &PartyActor,
        party_id: &PartyId,
        kind: PartyChatKind,
        body: String,
    ) -> Result<(), PartyError> {
        // Validate before taking the lock. Strip control characters and the
        // Unicode bidi overrides that could visually reorder a message in its
        // `dir="auto"` bubble; legitimate Cf joiners used by emoji/scripts are
        // kept.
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
        // Per-member anti-flood clock; the required gap is kind-specific, with
        // reactions throttled harder.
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

    /// Boolean compatibility wrapper for callers that only need liveness.
    /// HTTP handshakes use `connect_seat` to distinguish denial from failure.
    pub async fn note_connect(
        &self,
        party_id: &PartyId,
        user_id: &UserId,
        playback: &PlaybackService,
    ) -> bool {
        match self.connect_seat(party_id, user_id, playback).await {
            Ok(connection) => connection.is_some(),
            Err(error) => {
                tracing::debug!(%party_id, %user_id, %error, "party connection failed");
                false
            }
        }
    }

    pub async fn connect_seat(
        &self,
        party_id: &PartyId,
        user_id: &UserId,
        playback: &PlaybackService,
    ) -> Result<Option<PartyConnection>, PartyError> {
        // Snapshot seat presence and the item under the lock; never await the DB
        // with the room locked.
        let (history, item_id) = {
            let room = self.room(party_id).await?;
            let party = room.lock().await;
            let Some(seat) = party.seats.iter().find(|s| &s.user_id == user_id) else {
                return Ok(None);
            };
            (Arc::clone(&seat.history), party.item_id.clone())
        };
        // A clean denial evicts the seat; a transient DB problem fails open,
        // since the connection is the seat's liveness signal.
        let entitled = match media_item::find_by_id(&self.pool, item_id).await {
            Ok(item) => match self.seat_still_entitled(&item, user_id).await {
                Ok(()) => true,
                // Fail open only on a transient problem; a clean denial refuses
                // the connect.
                Err(e) => Self::entitlement_check_transient(&e),
            },
            Err(e) => Self::entitlement_check_transient(&PartyError::from(e)),
        };
        if !entitled {
            self.drop_seat(party_id, user_id, &history, playback).await;
            return Ok(None);
        }
        let room = self.room(party_id).await?;
        let snapshot = {
            let mut party = Self::prepare_connection(&room, &history, user_id, playback).await?;
            let now = Instant::now();
            let was_connected = {
                let Some(seat) = party
                    .seats
                    .iter_mut()
                    .find(|s| Arc::ptr_eq(&s.history, &history))
                else {
                    return Ok(None);
                };
                if seat.connections >= PARTY_MAX_CONNECTIONS_PER_SEAT {
                    // Per-seat connection bound: each open connection multiplies every
                    // broadcast for everyone, and legitimate multi-tab viewing is a handful.
                    return Ok(None);
                }
                let was_connected = seat.connected();
                seat.connections = seat.connections.saturating_add(1);
                seat.away_since = None;
                // A connect-time check is a full re-validation, so sync the sweep's
                // throttle clock and avoid an immediate re-probe.
                seat.last_entitlement_check = Some(now);
                was_connected
            };
            if !was_connected {
                Self::broadcast(&party, "party.updated", Self::updated_payload(&party, now));
                party
                    .seats
                    .iter()
                    .find(|s| &s.user_id == user_id)
                    .and_then(|seat| Self::seat_playback_snapshot(&party, seat, now))
            } else {
                None
            }
        };
        // First live connection is a true begin for this participant: reset
        // their row at the current party position (completion preserved).
        if let Some(snapshot) = snapshot {
            Self::begin_playback(playback, vec![snapshot]).await;
        }
        Ok(Some(PartyConnection(history)))
    }

    /// A party-SSE connection ended; the grace clock starts when the count hits
    /// zero. No-op when the seat or room is gone.
    pub async fn note_disconnect(
        &self,
        party_id: &PartyId,
        user_id: &UserId,
        playback: &PlaybackService,
    ) {
        self.disconnect_seat(party_id, user_id, playback, None)
            .await;
    }

    pub async fn disconnect_seat(
        &self,
        party_id: &PartyId,
        user_id: &UserId,
        playback: &PlaybackService,
        connection: Option<PartyConnection>,
    ) {
        let Ok(room) = self.room(party_id).await else {
            return;
        };
        let snapshot = {
            let mut party = room.lock().await;
            let now = Instant::now();
            let became_disconnected = {
                let Some(seat) = party.seats.iter_mut().find(|s| &s.user_id == user_id) else {
                    return;
                };
                if connection.is_some_and(|c| !Arc::ptr_eq(&seat.history, &c.0)) {
                    return;
                }
                let was_connected = seat.connected();
                seat.connections = seat.connections.saturating_sub(1);
                if seat.connections == 0 {
                    seat.away_since = Some(now);
                }
                was_connected && !seat.connected()
            };
            if became_disconnected {
                Self::broadcast(&party, "party.updated", Self::updated_payload(&party, now));
                party
                    .seats
                    .iter()
                    .find(|s| &s.user_id == user_id)
                    .and_then(|seat| Self::seat_playback_snapshot(&party, seat, now))
            } else {
                None
            }
        };
        if let Some(snapshot) = snapshot {
            Self::record_playback(playback, vec![snapshot]).await;
        }
    }

    /// Subscribe to a room's broadcast channel; the SSE route subscribes after
    /// the membership connect, so every receiver is a current participant.
    pub async fn room_receiver(
        &self,
        party_id: &PartyId,
    ) -> Option<broadcast::Receiver<EventEnvelope>> {
        let room = self.room(party_id).await.ok()?;
        let party = room.lock().await;
        Some(party.tx.subscribe())
    }

    /// Background sweep: evict seats past the grace or whose access lapsed, tear
    /// down empty rooms, and recover a Live room's crashed session. A completed
    /// session is normal — the room stays alive until the seats empty.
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
                self.teardown(&id, playback).await;
                continue;
            }
            // Evict connected seats whose grant/rating was revoked mid-party; the
            // HLS serving gate only re-checks when segments are requested.
            // Throttled per seat; disconnected seats are the grace pass's job.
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
                // An unloadable item skips the pass: a DB blip must not mass-evict,
                // and a vanished item is handled by the session-health path.
                if let Some(item) = item {
                    let mut lapsed = Vec::new();
                    let mut entitled = Vec::new();
                    for uid in &stale {
                        match self.seat_still_entitled(&item, uid).await {
                            Ok(()) => entitled.push(uid.clone()),
                            // A clean denial evicts; a transient DB problem leaves
                            // the clock untouched so the next sweep re-probes.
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
                        self.teardown(&id, playback).await;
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
                // End of item: the transcode finished but the party is not over
                // — the room ends by presence, so members keep control through the
                // completed tail and each client's media ends normally. The room
                // dissolves only when the seats empty or the re-mint ceiling hits.
                Some(_) => {}
                // Session gone (crash/admin kill/cleanup race) → re-mint at the
                // current position, bounded.
                None => {
                    self.recover_session(&room, &id, now, stream, playback, events)
                        .await
                }
            }
        }
    }

    /// Recover a Live room whose shared session crashed: re-mint at the current
    /// position, bounded by the retry ceiling. Transport state is preserved by
    /// the apply-time read, so a paused party recovers paused.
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
        // Re-read under the lock: the session may have been replaced, or the
        // room may no longer be Live.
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
        // A live session for this id means another flow already re-minted — skip.
        if self.ops.session_completed(&session_id).await.is_some() {
            return;
        }
        // Only a genuine failure consumes the retry ceiling: `Busy` means the slot
        // is held by another stream, so the room survives and retries next sweep,
        // and a success resets the counter inside `apply_mint`.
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
                let (snapshots, party) = {
                    let party = room.lock().await;
                    let snapshots = Self::connected_playback_snapshots(&party, now);
                    Self::broadcast(&party, "party.ended", Self::ended_payload("stream_failed"));
                    (snapshots, party)
                };
                drop(party);
                Self::record_playback(playback, snapshots).await;
                // Room-end path: release the party-keyed permit (the op lock is
                // already held).
                self.ops.prune_party_permit(party_id).await;
                self.remove(party_id).await;
            }
        }
    }

    /// 1 Hz heartbeat for Live, playing parties; paused rooms are static, so they
    /// are skipped to keep the channel quiet. Also checkpoints playback status
    /// on the same tick at the ~10 s cadence, without a second timer task.
    pub async fn heartbeat_tick(&self, now: Instant, playback: &PlaybackService) {
        for id in self.room_ids().await {
            let Ok(room) = self.room(&id).await else {
                continue;
            };
            let snapshots = {
                let mut party = room.lock().await;
                if party.state != PartyState::Live {
                    continue;
                }
                if !party.session.as_ref().is_some_and(|s| s.playing) {
                    continue;
                }
                Self::broadcast(
                    &party,
                    "party.transport",
                    Self::transport_payload(&party, now),
                );
                let due = party
                    .last_playback_checkpoint
                    .map(|at| now.duration_since(at) >= PARTY_PLAYBACK_CHECKPOINT_INTERVAL)
                    .unwrap_or(true);
                if due {
                    party.last_playback_checkpoint = Some(now);
                    Self::connected_playback_snapshots(&party, now)
                } else {
                    Vec::new()
                }
            };
            if !snapshots.is_empty() {
                Self::record_playback(playback, snapshots).await;
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------
