use super::*;
use crate::test_support;
use mariner_db::models::user_library;
use mariner_db::write_actor::WriteActorHandle;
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
        subtitle_track_id: Option<SubtitleId>,
    },
    End {
        session_id: String,
    },
    Prune {
        party_id: PartyId,
    },
}

/// Records every ops call and simulates the HLS session registry: a session is
/// live until ended, and `session_completed` answers for live sessions only.
#[derive(Clone)]
struct FakeOps {
    calls: Arc<StdMutex<Vec<OpsCall>>>,
    live: Arc<StdMutex<HashSet<String>>>,
    /// The completion answer for a LIVE session (end-of-item simulation).
    completed: Arc<StdMutex<bool>>,
    /// Successful starts left before `start_playback_session` fails.
    starts_allowed: Arc<StdMutex<usize>>,
    /// The failure returned once starts run out: Busy by default (a held slot),
    /// or NoPlayableContent when `fail_hard` — the genuine failure class the
    /// retry ceiling exists for.
    fail_hard: Arc<StdMutex<bool>>,
    /// Yield inside every mint so two concurrent re-mints can overlap in the
    /// serialization tests.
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
                // Yield so a second re-mint can overlap the first.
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
                subtitle_track_id: options.subtitle_track_id.clone(),
            });
            self.live.lock().unwrap().insert(session_id.clone());
            Ok(StartedHlsSession {
                info: crate::services::hls::HlsSessionInfo {
                    session_id,
                    session_dir: PathBuf::from("/tmp/party-test"),
                    master_playlist_path: PathBuf::from("/tmp/party-test/master.m3u8"),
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
        playback: PlaybackService::new(db.pool.clone()).with_write_actor(db.handle.clone()),
        events: EventBus::new(),
        _db: db,
    }
}

impl Ctx {
    fn service(&self, ops: FakeOps) -> PartyService {
        PartyService::new(self.stream.pool(), self.registry.clone()).with_session_ops(ops)
    }
    fn actor(&self, user: &mariner_db::models::user::User) -> PartyActor {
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

async fn seed_item(ctx: &Ctx, path: &str) -> (mariner_db::models::library::Library, ItemId) {
    let lib = test_support::seed_library(
        &ctx.handle,
        "PartyLib",
        mariner_db::models::library::LibraryType::Movie,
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

async fn subscribe(
    ctx: &Ctx,
    party_id: &PartyId,
) -> broadcast::Receiver<crate::events::EventEnvelope> {
    // Clone the sender out so the receiver outlives both guards.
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

/// Unpack an envelope for the existing name/payload assertions.
fn split(envelope: crate::events::EventEnvelope) -> (String, String) {
    (envelope.name, envelope.payload)
}

// -- Tests ----------------------------------------------------------------------

#[test]
fn position_advances_only_while_playing() {
    let t0 = Instant::now();
    let mut session = PartySession {
        session_id: "s".into(),
        session_start_seconds: 0.0,
        tier_names: vec![],
        subtitle_track_id: None,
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

    let view = svc
        .create(&admin_actor(&admin.id), item.clone())
        .await
        .expect("admin create");
    assert_eq!(view.state, PartyState::Lobby);
    assert_eq!(view.seats.len(), 1);
    assert_eq!(view.seats[0].user_id, admin.id);

    let err = svc
        .create(&ctx.actor(&standard), item.clone())
        .await
        .unwrap_err();
    assert!(matches!(err, PartyError::ItemUnavailable(_)), "got {err:?}");

    mariner_db::models::user_library::grant(&ctx.handle, standard.id.clone(), lib.id.clone())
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
    // The lobby/discovery label must carry the SHOW and season for a TV
    // episode, never a bare episode title.
    let ctx = ctx().await;
    let admin = test_support::seed_user(&ctx.handle, "admin", true).await;
    let lib = test_support::seed_library(
        &ctx.handle,
        "TV",
        mariner_db::models::library::LibraryType::Tv,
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
    // Two people agreeing to watch the same movie must end in one room; a
    // second create returns the first.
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
    // The second creator is not auto-seated — create is not join.
    assert!(
        second.seats.iter().all(|s| s.user_id != mom.id),
        "the returning creator is a non-member"
    );
}

#[tokio::test]
async fn create_and_teardown_publish_presence_events() {
    // Creation and removal publish `party.created` / `party.ended` on the
    // viewer feed for non-member discovery; the payload is party id/state only.
    let ctx = ctx().await;
    let alice = test_support::seed_user(&ctx.handle, "alice", true).await;
    let (_lib, item) = seed_item(&ctx, "/movies/presence.mkv").await;

    let (tx, mut rx) = broadcast::channel(16);
    let svc = ctx.service(FakeOps::default()).with_presence_events(tx);
    let party = svc.create(&admin_actor(&alice.id), item).await.unwrap();

    let envelope = rx.recv().await.unwrap();
    assert_eq!(
        envelope.audience,
        crate::events::EventAudience::Authenticated
    );
    let (name, data) = split(envelope);
    assert_eq!(name, "party.created");
    let json: Value = serde_json::from_str(&data).unwrap();
    assert_eq!(json["party_id"], party.id.to_string());
    assert_eq!(json["state"], "lobby");
    assert!(
        json.get("item_id").is_none(),
        "presence must not leak the item identity to a non-member"
    );

    // The last leave tears the room down and publishes the matching ended event.
    svc.leave(&admin_actor(&alice.id), &party.id, &ctx.playback)
        .await
        .expect("leave");
    let (name, data) = split(rx.recv().await.unwrap());
    assert_eq!(name, "party.ended");
    let json: Value = serde_json::from_str(&data).unwrap();
    assert_eq!(json["party_id"], party.id.to_string());
    assert_eq!(json["state"], "lobby");
}

#[tokio::test]
async fn registry_room_exists_tracks_room_lifecycle() {
    // The HLS idle arm consults `room_exists`: room presence supersedes the idle
    // watchdog for the session's whole life.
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
    svc.leave(&admin_actor(&alice.id), &party.id, &ctx.playback)
        .await
        .expect("leave");
    assert!(
        !ctx.registry.room_exists(&party.id).await,
        "room gone after the last member leaves"
    );
}

#[tokio::test]
async fn summary_seat_count_counts_connected_watchers_only() {
    // "N watching" counts connected seats; a registered but away seat must not
    // inflate the number.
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

    let summaries = svc.list(&admin_actor(&alice.id)).await;
    let s = summaries.iter().find(|s| s.id == party_id).unwrap();
    assert_eq!(s.seat_count, 0, "no connected seat, no watcher");

    // Alice's lobby SSE opens → 1 watching; Mom's too → 2.
    assert!(svc.note_connect(&party_id, &alice.id, &ctx.playback).await);
    let summaries = svc.list(&admin_actor(&alice.id)).await;
    let s = summaries.iter().find(|s| s.id == party_id).unwrap();
    assert_eq!(s.seat_count, 1);
    assert!(svc.note_connect(&party_id, &mom.id, &ctx.playback).await);
    let summaries = svc.list(&admin_actor(&alice.id)).await;
    let s = summaries.iter().find(|s| s.id == party_id).unwrap();
    assert_eq!(s.seat_count, 2);

    // Mom closes the SSE: back to 1. The seat still exists within the grace but
    // is not watching.
    svc.note_disconnect(&party_id, &mom.id, &ctx.playback).await;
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

    // Mint options are keyed to the party, never the starter's user id.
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
    let (name, data) = split(rx.recv().await.unwrap());
    assert_eq!(name, "party.transport");
    let json: Value = serde_json::from_str(&data).unwrap();
    let transport = &json["transport"];
    assert_eq!(transport["playing"], false);
    assert_eq!(transport["paused_by"]["user_id"], alice.id.to_string());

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

    svc.send_chat(
        &admin_actor(&mom.id),
        &party_id,
        PartyChatKind::Text,
        "أحبك ❤️".into(),
    )
    .await
    .expect("text");
    let (name, data) = split(rx.recv().await.unwrap());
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

    // A reaction rides the same event (the animation is garnish, the chat line
    // is the record).
    svc.send_chat(
        &admin_actor(&alice.id),
        &party_id,
        PartyChatKind::Reaction,
        "🔥".into(),
    )
    .await
    .expect("reaction");
    let (name, data) = split(rx.recv().await.unwrap());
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

    // Pre-fill the ring to capacity under the lock; the per-member cooldown makes
    // a real burst impractical.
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
    // A viewer with no seat sees the room, never its messages.
    let stranger_view = svc
        .get(&admin_actor(&stranger.id), &party_id)
        .await
        .unwrap();
    assert!(stranger_view.recent_chat.is_empty());
    assert_eq!(stranger_view.seats.len(), 2);
}

#[test]
fn reaction_whitelist_is_unique_and_intentional() {
    // The web preset strip must mirror this set; pin the length and a few key
    // members so an accidental edit on either side is a visible diff.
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

    // Park the timeline at 120 s; a fresh party sits at ~0, which would make any
    // forward seek out-of-window.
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

/// A participant selecting (or clearing) a burnable bitmap track re-mints the
/// shared session with that track at the room's current position; the choice
/// survives later re-mints, and unburnable/missing tracks are rejected without
/// touching the live session.
#[tokio::test]
async fn set_subtitle_remints_with_the_selected_track_and_rejects_unburnable() {
    use crate::{NewSubtitle, SubtitleSource};
    use mariner_db::models::subtitle;

    let ctx = ctx().await;
    let alice = test_support::seed_user(&ctx.handle, "alice", true).await;
    let (_lib, item) = seed_item(&ctx, "/movies/pgs.mkv").await;
    let now = test_support::now_secs();
    let base = NewSubtitle {
        media_item_id: item.clone(),
        language: Some("eng".to_owned()),
        title: None,
        format: "hdmv_pgs_subtitle".to_owned(),
        source: SubtitleSource::Embedded,
        forced: false,
        is_default: false,
        hearing_impaired: false,
        track_index: Some(2),
        file_path: None,
        converted_path: None,
        provider: None,
        provider_file_id: None,
        created_at: now,
        updated_at: now,
    };
    subtitle::insert_or_ignore(&ctx.handle, &base)
        .await
        .expect("pgs row");
    subtitle::insert_or_ignore(
        &ctx.handle,
        &NewSubtitle {
            format: "srt".to_owned(),
            track_index: Some(1),
            ..base
        },
    )
    .await
    .expect("text row");
    let rows = subtitle::find_by_media_item_id(&ctx._db.pool, item.clone())
        .await
        .expect("rows");
    let pgs_id = rows
        .iter()
        .find(|r| r.format == "hdmv_pgs_subtitle")
        .expect("pgs")
        .id
        .clone();
    let text_id = rows
        .iter()
        .find(|r| r.format == "srt")
        .expect("srt")
        .id
        .clone();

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
    {
        let rooms = ctx.registry.rooms.read().await;
        let mut party = rooms.get(&party_id).unwrap().lock().await;
        let session = party.session.as_mut().unwrap();
        session.base_seconds = 120.0;
        session.base_timestamp = Instant::now();
    }
    let mut rx = subscribe(&ctx, &party_id).await;

    // Selecting the PGS track re-mints at the current position with burn-in.
    svc.control(
        &admin_actor(&alice.id),
        &party_id,
        PartyControl::SetSubtitle {
            track_id: Some(pgs_id.clone()),
        },
        &ctx.stream,
        &ctx.playback,
        &ctx.events,
    )
    .await
    .expect("set subtitle");
    let (name, data) = split(rx.recv().await.unwrap());
    assert_eq!(name, "party.transport");
    let json: Value = serde_json::from_str(&data).unwrap();
    assert_eq!(
        json["transport"]["session"]["subtitle_track_id"],
        pgs_id.to_string()
    );
    {
        let calls = ops.calls.lock().unwrap();
        assert!(
            calls.iter().any(|c| matches!(c, OpsCall::End { .. })),
            "old session ended: {calls:?}"
        );
        let (start_seconds, subtitle_track_id) = calls
            .iter()
            .rev()
            .find_map(|c| match c {
                OpsCall::Start {
                    start_seconds,
                    subtitle_track_id,
                    ..
                } => Some((*start_seconds, subtitle_track_id.clone())),
                _ => None,
            })
            .expect("new mint");
        assert!(
            (start_seconds - 120.0).abs() < 2.0,
            "re-mint anchored at the room position, got {start_seconds}"
        );
        assert_eq!(subtitle_track_id, Some(pgs_id.clone()));
    }

    // Selecting the same track is a no-op (no extra mint).
    let calls_before = ops.calls.lock().unwrap().len();
    svc.control(
        &admin_actor(&alice.id),
        &party_id,
        PartyControl::SetSubtitle {
            track_id: Some(pgs_id.clone()),
        },
        &ctx.stream,
        &ctx.playback,
        &ctx.events,
    )
    .await
    .expect("same subtitle");
    assert_eq!(ops.calls.lock().unwrap().len(), calls_before);

    // A later far seek keeps the party-selected track in the new session.
    svc.control(
        &admin_actor(&alice.id),
        &party_id,
        PartyControl::Seek { position: 900.0 },
        &ctx.stream,
        &ctx.playback,
        &ctx.events,
    )
    .await
    .expect("far seek");
    let calls = ops.calls.lock().unwrap().clone();
    let last_start = calls
        .iter()
        .rev()
        .find_map(|c| match c {
            OpsCall::Start {
                start_seconds,
                subtitle_track_id,
                ..
            } => Some((*start_seconds, subtitle_track_id.clone())),
            _ => None,
        })
        .expect("seek mint");
    assert_eq!(last_start, (900.0, Some(pgs_id.clone())));

    // Unburnable text and missing tracks reject before ending the live session.
    let calls_before = ops.calls.lock().unwrap().len();
    let err = svc
        .control(
            &admin_actor(&alice.id),
            &party_id,
            PartyControl::SetSubtitle {
                track_id: Some(text_id),
            },
            &ctx.stream,
            &ctx.playback,
            &ctx.events,
        )
        .await
        .unwrap_err();
    assert!(
        matches!(err, PartyError::SubtitleUnsupported(_)),
        "got {err:?}"
    );
    let err = svc
        .control(
            &admin_actor(&alice.id),
            &party_id,
            PartyControl::SetSubtitle {
                track_id: Some(SubtitleId::new()),
            },
            &ctx.stream,
            &ctx.playback,
            &ctx.events,
        )
        .await
        .unwrap_err();
    assert!(
        matches!(err, PartyError::SubtitleTrackNotFound(_)),
        "got {err:?}"
    );
    assert_eq!(ops.calls.lock().unwrap().len(), calls_before);

    // Clearing (Off/text selection) re-mints without burn-in.
    svc.control(
        &admin_actor(&alice.id),
        &party_id,
        PartyControl::SetSubtitle { track_id: None },
        &ctx.stream,
        &ctx.playback,
        &ctx.events,
    )
    .await
    .expect("clear subtitle");
    let calls = ops.calls.lock().unwrap().clone();
    let last_subtitle = calls
        .iter()
        .rev()
        .find_map(|c| match c {
            OpsCall::Start {
                subtitle_track_id, ..
            } => Some(subtitle_track_id.clone()),
            _ => None,
        })
        .expect("clear mint");
    assert_eq!(last_subtitle, None);
}

#[tokio::test]
async fn far_seek_into_the_final_second_mints_with_end_runway() {
    // A re-mint in the final second produces no segments and stalls every member,
    // so the anchor caps at `duration − PARTY_MINT_END_RUNWAY_S` and the tail
    // plays out to `ended`.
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

    // The fake reports 7200 s, so a seek to 7199.9 must cap at 7199.0.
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
    svc.note_disconnect(&party_id, &alice.id, &ctx.playback)
        .await;
    assert!(svc.note_connect(&party_id, &alice.id, &ctx.playback).await);
    // Connect-then-disconnect: a raced disconnect must not mark a still-connected
    // seat away.
    assert!(svc.note_connect(&party_id, &alice.id, &ctx.playback).await);
    svc.note_disconnect(&party_id, &alice.id, &ctx.playback)
        .await;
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
    assert!(
        !svc.note_connect(&party_id, &stranger.id, &ctx.playback)
            .await
    );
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
    // The party ends by presence, never by encoder exit: a completed session is
    // normal, the room stays, and teardown waits for the seat grace.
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
    // Sweep within the seat grace so the session-health pass runs before the seat
    // is evicted.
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
    // Completion is not a room-end path: no session end, permit prune, or
    // party.ended.
    let calls = ops.calls.lock().unwrap().clone();
    assert!(!calls.iter().any(|c| matches!(c, OpsCall::End { .. })));
    assert!(!calls.iter().any(|c| matches!(c, OpsCall::Prune { .. })));
    assert!(
        tokio::time::timeout(Duration::from_millis(250), rx.recv())
            .await
            .is_err(),
        "no party.ended on completion"
    );

    // Members keep control through the completed tail: pause works, and a far
    // seek still re-mints, so a near-end seek does not die with the room.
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
            Ok(envelope) if envelope.name == "party.transport"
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

    // Only the initial mint succeeds; every re-mint fails with a genuine encoder
    // error, the class the ceiling exists for (Busy is deferred).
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
    assert!(
        ops.calls
            .lock()
            .unwrap()
            .iter()
            .any(|c| matches!(c, OpsCall::Prune { party_id: pid } if *pid == party_id))
    );
}

#[tokio::test]
async fn recover_session_defers_busy_without_consuming_the_retry_ceiling() {
    // A crashed session whose re-mint hits Busy must not consume the retry
    // ceiling: Busy is transient and resolves by itself.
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

    // Far past the old ceiling the room is still alive — every sweep defers on
    // Busy.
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
    // `start` re-checks the room under the session-op lock before minting, so a
    // teardown that wins the lock first cannot be followed by a mint into the
    // void.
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

    // Every interleaving is legal, but the minted session must never outlive the
    // room.
    let actor = admin_actor(&alice.id);
    let (start_res, _leave_res) = tokio::join!(
        svc.start(&actor, &party_id, &ctx.stream, &ctx.playback, &ctx.events,),
        async { svc.leave(&actor, &party_id, &ctx.playback).await },
    );
    let _ = start_res;
    tokio::time::sleep(Duration::from_millis(60)).await;

    assert!(ctx.registry.rooms.read().await.is_empty(), "room torn down");
    assert!(
        ops.live.lock().unwrap().is_empty(),
        "no orphaned session — every minted session was ended or never minted"
    );
}

#[tokio::test]
async fn concurrent_starts_serialize_without_a_wasted_mint() {
    // The loser of two concurrent Starts re-checks under the op lock, sees Live,
    // and returns without minting a wasted session.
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

    // Exactly one mint: the loser returned before minting.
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
    // A dedupe return to a caller with no seat gets the same seat-gated view as
    // `get` — never the members' chat.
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

    // A non-member's create returns the room with the ring emptied.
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
    // One user must not fill the registry alone; create is the strict gate and
    // join is best-effort.
    let ctx = ctx().await;
    let alice = test_support::seed_user(&ctx.handle, "alice", true).await;
    let mom = test_support::seed_user(&ctx.handle, "mom", true).await;
    let lib = test_support::seed_library(
        &ctx.handle,
        "QuotaLib",
        mariner_db::models::library::LibraryType::Movie,
        "",
    )
    .await;

    let svc = ctx.service(FakeOps::default());
    let mut party_ids = Vec::new();
    for n in 0..PARTY_MAX_ACTIVE_ROOMS_PER_USER {
        let item =
            test_support::seed_media_item(&ctx.handle, &lib.id, &format!("/movies/quota{n}.mkv"))
                .await
                .id;
        let party = svc.create(&admin_actor(&alice.id), item).await.unwrap();
        party_ids.push(party.id);
    }
    // The next create is refused even though the global cap is nowhere near.
    let over = test_support::seed_media_item(&ctx.handle, &lib.id, "/movies/quota-over.mkv")
        .await
        .id;
    let err = svc.create(&admin_actor(&alice.id), over).await.unwrap_err();
    assert!(
        matches!(err, PartyError::TooManyActiveParties),
        "got {err:?}"
    );

    // Join is bounded the same way: past the cap, even an existing room refuses.
    for pid in &party_ids {
        svc.join(&ctx.actor(&mom), pid).await.expect("mom joins");
    }
    let host = test_support::seed_user(&ctx.handle, "host", true).await;
    let join_over = test_support::seed_media_item(&ctx.handle, &lib.id, "/movies/join-over.mkv")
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
    // Each open connection fans out every broadcast, so excess connections are
    // refused instead of multiplying work.
    let ctx = ctx().await;
    let alice = test_support::seed_user(&ctx.handle, "alice", true).await;
    let (_lib, item) = seed_item(&ctx, "/movies/cap.mkv").await;

    let svc = ctx.service(FakeOps::default());
    let party = svc.create(&admin_actor(&alice.id), item).await.unwrap();
    let party_id = party.id;

    for _ in 0..PARTY_MAX_CONNECTIONS_PER_SEAT {
        assert!(
            svc.note_connect(&party_id, &alice.id, &ctx.playback).await,
            "within the cap"
        );
    }
    assert!(
        !svc.note_connect(&party_id, &alice.id, &ctx.playback).await,
        "past the cap the connect is refused"
    );
    let rooms = ctx.registry.rooms.read().await;
    let party = rooms.get(&party_id).unwrap().lock().await;
    let seat = party.seats.iter().find(|s| s.user_id == alice.id).unwrap();
    assert_eq!(seat.connections, PARTY_MAX_CONNECTIONS_PER_SEAT);
}

#[tokio::test]
async fn chat_strips_bidi_override_controls() {
    // Bidi override/isolate controls could reorder a message inside its
    // `dir="auto"` bubble, so they are stripped with the Cc controls.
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
    // A backward nudge into [session_start − 1, session_start) passes the
    // in-window check but has no encoded content, so the anchor clamps up to the
    // window start and media-time mapping never goes negative.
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

    svc.leave(&admin_actor(&alice.id), &party_id, &ctx.playback)
        .await
        .expect("alice leaves");
    let rooms = ctx.registry.rooms.read().await;
    let room = rooms.get(&party_id).unwrap().clone();
    drop(rooms);
    let party = room.lock().await;
    assert_eq!(party.seats.len(), 1);
    assert_eq!(party.seats[0].user_id, mom.id);
    drop(party);

    svc.leave(&admin_actor(&mom.id), &party_id, &ctx.playback)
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
    // A crashed session recovers at the current position WITH its transport
    // state: a paused party recovers paused, never silently playing.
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

    // Recover within the seat grace so the room is not torn down first.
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
    // The mint targeted the paused position (sub-second drift tolerated).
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
    // The HLS resume gate's view: `Some(playing)` once Live with a session,
    // `None` for Lobby/gone, so a paused room never wakes its transcode.
    let ctx = ctx().await;
    let alice = test_support::seed_user(&ctx.handle, "alice", true).await;
    let (_lib, item) = seed_item(&ctx, "/movies/playing.mkv").await;

    let ops = FakeOps::default();
    let svc = ctx.service(ops.clone());
    let party = svc.create(&admin_actor(&alice.id), item).await.unwrap();
    let party_id = party.id;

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
    // Two simultaneous out-of-window seeks must not both end the old session and
    // mint over each other; replacement is serialized, and the loser re-evaluates
    // against the winner's fresh session.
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

    // Clone the call log before asserting so the guard does not survive the
    // awaits.
    let calls = ops.calls.lock().unwrap().clone();
    // The original session is ended exactly once, never once per concurrent
    // remint.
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
    // Both far targets were applied; the loser re-minted at its own target.
    let starts: Vec<f64> = calls
        .iter()
        .filter_map(|c| match c {
            OpsCall::Start { start_seconds, .. } => Some(*start_seconds),
            _ => None,
        })
        .collect();
    assert_eq!(starts.len(), 3, "initial + two re-mints: {starts:?}");
    assert!(starts.contains(&900.0) && starts.contains(&1_800.0));

    // `Party.session` points at a live session, and only one session stays live.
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
    // A teardown racing a re-mint must not land between the mint and its apply,
    // which would orphan a live session holding the transcode slot.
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

    // Kick off a far seek, then leave while the re-mint is mid-mint.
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
    svc.leave(&admin_actor(&mom.id), &party_id, &ctx.playback)
        .await
        .expect("mom leaves");
    tokio::time::sleep(Duration::from_millis(20)).await;
    svc.leave(&admin_actor(&alice.id), &party_id, &ctx.playback)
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
    // The heartbeat keeps followers drift-corrected while playing; a paused party
    // is static and stays quiet.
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
    svc.heartbeat_tick(Instant::now(), &ctx.playback).await;
    let (name, data) = split(
        tokio::time::timeout(Duration::from_secs(1), rx.recv())
            .await
            .expect("heartbeat while playing")
            .expect("channel open"),
    );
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
    let envelope = tokio::time::timeout(Duration::from_secs(1), rx.recv())
        .await
        .expect("pause broadcast")
        .unwrap();
    let name = envelope.name;
    assert_eq!(name, "party.transport");
    svc.heartbeat_tick(Instant::now(), &ctx.playback).await;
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
    let envelope = tokio::time::timeout(Duration::from_secs(1), rx.recv())
        .await
        .expect("play broadcast")
        .unwrap();
    let name = envelope.name;
    assert_eq!(name, "party.transport");
    svc.heartbeat_tick(Instant::now(), &ctx.playback).await;
    let (name, data) = split(
        tokio::time::timeout(Duration::from_secs(1), rx.recv())
            .await
            .expect("heartbeat after resume")
            .unwrap(),
    );
    assert_eq!(name, "party.transport");
    let json: Value = serde_json::from_str(&data).unwrap();
    assert_eq!(json["transport"]["playing"], true);
}

#[tokio::test]
async fn revoked_member_loses_control_and_cannot_reconnect() {
    // A revoked grant must strip the member's room powers (control) and their
    // ability to re-arm the seat's liveness (SSE connect).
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
    assert!(svc.note_connect(&party_id, &kid.id, &ctx.playback).await);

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
    svc.note_disconnect(&party_id, &kid.id, &ctx.playback).await;
    assert!(!svc.note_connect(&party_id, &kid.id, &ctx.playback).await);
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
    // Both seats connect while entitled, so their connect-time checks are fresh.
    assert!(svc.note_connect(&party_id, &admin.id, &ctx.playback).await);
    assert!(svc.note_connect(&party_id, &kid.id, &ctx.playback).await);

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

    // Past the window the sweep re-probes and evicts the lapsed seat; the room
    // stays Live.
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
    // Party rooms churn, so teardown prunes the party-keyed permit after ending
    // the session; the session-op lock keeps a re-mint from re-acquiring it.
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

    svc.leave(&admin_actor(&alice.id), &party_id, &ctx.playback)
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
    // The list filter is a batched mirror of `ensure_visible`: an admin sees every
    // room, a granted user only their own library's, and an ungranted actor
    // nothing (no existence leak).
    let ctx = ctx().await;
    let admin = test_support::seed_user(&ctx.handle, "admin", true).await;
    let alice = test_support::seed_user(&ctx.handle, "alice", false).await;
    let lib_a = test_support::seed_library(
        &ctx.handle,
        "ListLibA",
        mariner_db::models::library::LibraryType::Movie,
        "",
    )
    .await;
    let item_a = test_support::seed_media_item(&ctx.handle, &lib_a.id, "/movies/list_a.mkv")
        .await
        .id;
    let lib_b = test_support::seed_library(
        &ctx.handle,
        "ListLibB",
        mariner_db::models::library::LibraryType::Movie,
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

async fn playback_row(ctx: &Ctx, user_id: &UserId, item_id: &ItemId) -> crate::PlaybackState {
    ctx.playback
        .get_state(user_id.clone(), item_id.clone(), true, None)
        .await
        .expect("get playback state")
        .expect("playback row")
}

#[tokio::test]
async fn party_start_begins_connected_seats_and_preserves_completion() {
    let ctx = ctx().await;
    let alice = test_support::seed_user(&ctx.handle, "alice", true).await;
    let mom = test_support::seed_user(&ctx.handle, "mom", true).await;
    let (_lib, item) = seed_item(&ctx, "/movies/party_begin.mkv").await;

    // Both finished the movie once.
    for user in [&alice, &mom] {
        ctx.playback
            .update_position(user.id.clone(), item.clone(), 7_000.0, 7_200.0, true, None)
            .await
            .expect("seed completed row");
    }

    let svc = ctx.service(FakeOps::default());
    let party = svc
        .create(&admin_actor(&alice.id), item.clone())
        .await
        .unwrap();
    let party_id = party.id;
    svc.join(&admin_actor(&mom.id), &party_id).await.unwrap();
    // Only Alice has a live connection when the room starts.
    assert!(svc.note_connect(&party_id, &alice.id, &ctx.playback).await);
    svc.start(
        &admin_actor(&alice.id),
        &party_id,
        &ctx.stream,
        &ctx.playback,
        &ctx.events,
    )
    .await
    .expect("start");

    let alice_row = playback_row(&ctx, &alice.id, &item).await;
    assert_eq!(
        alice_row.position_seconds, 0.0,
        "begin resets position to 0"
    );
    assert!(alice_row.completed, "begin preserves completion");
    assert_eq!(alice_row.play_count, 1);

    let mom_row = playback_row(&ctx, &mom.id, &item).await;
    assert_eq!(
        mom_row.position_seconds, 7_000.0,
        "an unconnected seat is not reset"
    );
    assert!(mom_row.completed);
}

#[tokio::test]
async fn party_progress_writes_on_pause_seek_and_leave_snapshot() {
    let ctx = ctx().await;
    let alice = test_support::seed_user(&ctx.handle, "alice", true).await;
    let mom = test_support::seed_user(&ctx.handle, "mom", true).await;
    let (_lib, item) = seed_item(&ctx, "/movies/party_progress.mkv").await;

    let svc = ctx.service(FakeOps::default());
    let party = svc
        .create(&admin_actor(&alice.id), item.clone())
        .await
        .unwrap();
    let party_id = party.id;
    svc.join(&admin_actor(&mom.id), &party_id).await.unwrap();
    assert!(svc.note_connect(&party_id, &alice.id, &ctx.playback).await);
    assert!(svc.note_connect(&party_id, &mom.id, &ctx.playback).await);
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
        let room = rooms.get(&party_id).unwrap().clone();
        let mut p = room.lock().await;
        let session = p.session.as_mut().unwrap();
        session.base_seconds = 1_000.0;
        session.base_timestamp = Instant::now();
    }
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
    for user in [&alice, &mom] {
        let row = playback_row(&ctx, &user.id, &item).await;
        assert!(
            row.position_seconds >= 1_000.0 && row.position_seconds < 1_010.0,
            "pause writes the paused clock, got {}",
            row.position_seconds
        );
    }

    // Far seek while paused re-mints at the target and writes both seats.
    svc.control(
        &admin_actor(&alice.id),
        &party_id,
        PartyControl::Seek { position: 2_000.0 },
        &ctx.stream,
        &ctx.playback,
        &ctx.events,
    )
    .await
    .expect("seek");
    for user in [&alice, &mom] {
        let row = playback_row(&ctx, &user.id, &item).await;
        assert!(
            (row.position_seconds - 2_000.0).abs() < 2.0,
            "seek writes the target, got {}",
            row.position_seconds
        );
    }

    // Advance the paused clock without a transport event, then leave: the
    // leaver's snapshot is taken before removal at the latest party time.
    {
        let rooms = ctx.registry.rooms.read().await;
        let room = rooms.get(&party_id).unwrap().clone();
        let mut p = room.lock().await;
        p.session.as_mut().unwrap().base_seconds = 3_000.0;
    }
    svc.leave(&admin_actor(&mom.id), &party_id, &ctx.playback)
        .await
        .expect("mom leaves");
    let mom_row = playback_row(&ctx, &mom.id, &item).await;
    assert!(
        (mom_row.position_seconds - 3_000.0).abs() < 2.0,
        "leave snapshots the latest party time, got {}",
        mom_row.position_seconds
    );
    let alice_row = playback_row(&ctx, &alice.id, &item).await;
    assert!(
        (alice_row.position_seconds - 2_000.0).abs() < 2.0,
        "other seats are untouched by this leave"
    );

    // Last seat leaving still snapshots before teardown.
    {
        let rooms = ctx.registry.rooms.read().await;
        let room = rooms.get(&party_id).unwrap().clone();
        let mut p = room.lock().await;
        p.session.as_mut().unwrap().base_seconds = 3_500.0;
    }
    svc.leave(&admin_actor(&alice.id), &party_id, &ctx.playback)
        .await
        .expect("alice leaves");
    let alice_row = playback_row(&ctx, &alice.id, &item).await;
    assert!(
        (alice_row.position_seconds - 3_500.0).abs() < 2.0,
        "last-seat leave snapshots before teardown, got {}",
        alice_row.position_seconds
    );
    assert!(ctx.registry.rooms.read().await.is_empty());
}

#[tokio::test]
async fn party_disconnect_snapshots_and_reconnect_begins_at_current_clock() {
    let ctx = ctx().await;
    let alice = test_support::seed_user(&ctx.handle, "alice", true).await;
    let (_lib, item) = seed_item(&ctx, "/movies/party_disc.mkv").await;

    let svc = ctx.service(FakeOps::default());
    let party = svc
        .create(&admin_actor(&alice.id), item.clone())
        .await
        .unwrap();
    let party_id = party.id;
    assert!(svc.note_connect(&party_id, &alice.id, &ctx.playback).await);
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
        let room = rooms.get(&party_id).unwrap().clone();
        let mut p = room.lock().await;
        let session = p.session.as_mut().unwrap();
        session.base_seconds = 1_500.0;
        session.base_timestamp = Instant::now();
    }
    svc.note_disconnect(&party_id, &alice.id, &ctx.playback)
        .await;
    let row = playback_row(&ctx, &alice.id, &item).await;
    assert!(
        row.position_seconds >= 1_500.0 && row.position_seconds < 1_505.0,
        "disconnect snapshots the current clock, got {}",
        row.position_seconds
    );

    // Reconnect while Live begins at the current party clock.
    {
        let rooms = ctx.registry.rooms.read().await;
        let room = rooms.get(&party_id).unwrap().clone();
        let mut p = room.lock().await;
        let session = p.session.as_mut().unwrap();
        session.base_seconds = 3_000.0;
        session.base_timestamp = Instant::now();
    }
    assert!(svc.note_connect(&party_id, &alice.id, &ctx.playback).await);
    let row = playback_row(&ctx, &alice.id, &item).await;
    assert!(
        row.position_seconds >= 3_000.0 && row.position_seconds < 3_005.0,
        "reconnect begins at the current clock, got {}",
        row.position_seconds
    );
}

#[tokio::test]
async fn party_initialization_late_second_anchor_cannot_overwrite_a_seek() {
    late_anchor_after_seek(false).await;
}

#[tokio::test]
async fn party_initialization_late_anchor_recovers_a_buffered_seek() {
    late_anchor_after_seek(true).await;
}

async fn late_anchor_after_seek(fail_seek: bool) {
    let ctx = ctx().await;
    let alice = test_support::seed_user(&ctx.handle, "alice", true).await;
    let bob = test_support::seed_user(&ctx.handle, "bob", true).await;
    let (_, item) = seed_item(&ctx, "/movies/late.mkv").await;
    let svc = ctx.service(FakeOps::default());
    let actor = admin_actor(&alice.id);
    let id = svc.create(&actor, item.clone()).await.unwrap().id;
    svc.join(&admin_actor(&bob.id), &id).await.unwrap();
    assert!(svc.note_connect(&id, &alice.id, &ctx.playback).await);
    assert!(svc.note_connect(&id, &bob.id, &ctx.playback).await);
    let room = svc.room(&id).await.unwrap();
    let history = Arc::clone(&room.lock().await.seats[0].history);
    let hold = history.hold_writes().await;
    let mut events = subscribe(&ctx, &id).await;
    let seek = async {
        events.recv().await.unwrap();
        let newer = {
            let mut party = room.lock().await;
            let now = Instant::now();
            let session = party.session.as_mut().unwrap();
            session.playing = false;
            session.base_seconds = 1500.0;
            PartyService::seat_playback_snapshot(&party, &party.seats[1], now).unwrap()
        };
        let unavailable = PlaybackService::new(ctx._db.pool.clone());
        let playback = if fail_seek {
            &unavailable
        } else {
            &ctx.playback
        };
        PartyService::record_playback(playback, vec![newer]).await;
        drop(hold);
    };
    let (result, ()) = tokio::join!(
        svc.start(&actor, &id, &ctx.stream, &ctx.playback, &ctx.events),
        seek
    );
    result.unwrap();
    assert_eq!(
        playback_row(&ctx, &bob.id, &item).await.position_seconds,
        1500.0
    );
}

#[tokio::test]
async fn party_initialization_live_join_recovers_anchor_even_below_the_progress_floor() {
    let ctx = ctx().await;
    let alice = test_support::seed_user(&ctx.handle, "alice", true).await;
    let (_, item) = seed_item(&ctx, "/movies/live-join.mkv").await;
    let svc = ctx.service(FakeOps::default());
    let actor = admin_actor(&alice.id);
    let id = svc.create(&actor, item.clone()).await.unwrap().id;
    svc.start(&actor, &id, &ctx.stream, &ctx.playback, &ctx.events)
        .await
        .unwrap();
    let room = svc.room(&id).await.unwrap();
    {
        let mut party = room.lock().await;
        let session = party.session.as_mut().unwrap();
        session.playing = false;
        session.base_seconds = 42.0;
    }
    let unavailable = PlaybackService::new(ctx._db.pool.clone());
    assert!(svc.note_connect(&id, &alice.id, &unavailable).await);
    let tick = {
        let mut party = room.lock().await;
        party.session.as_mut().unwrap().base_seconds = 70.0;
        PartyService::connected_playback_snapshots(&party, Instant::now())
    };
    PartyService::record_playback(&ctx.playback, tick).await;
    assert_eq!(
        playback_row(&ctx, &alice.id, &item).await.position_seconds,
        42.0
    );
}

#[tokio::test]
async fn party_initialization_failed_anchor_recovers_only_on_its_original_base() {
    use mariner_db::models::playback_state::{self, PlaybackChange, PlaybackMutation};
    let ctx = ctx().await;
    let alice = test_support::seed_user(&ctx.handle, "alice", true).await;
    let bob = test_support::seed_user(&ctx.handle, "bob", true).await;
    let (_, item) = seed_item(&ctx, "/movies/recover.mkv").await;
    let svc = ctx.service(FakeOps::default());
    let actor = admin_actor(&alice.id);
    let id = svc.create(&actor, item.clone()).await.unwrap().id;
    svc.join(&admin_actor(&bob.id), &id).await.unwrap();
    for user in [&alice.id, &bob.id] {
        assert!(svc.note_connect(&id, user, &ctx.playback).await);
        ctx.playback
            .update_position(user.clone(), item.clone(), 900.0, 7200.0, true, None)
            .await
            .unwrap();
    }
    // Reads work during start, but the actor is unavailable for both anchors.
    let unavailable = PlaybackService::new(ctx._db.pool.clone());
    svc.start(&actor, &id, &ctx.stream, &unavailable, &ctx.events)
        .await
        .unwrap();
    assert!(
        playback_state::compare_and_set(
            &ctx.handle,
            PlaybackMutation {
                expected_revision: 1,
                receipt: None,
                change: PlaybackChange::Reset(bob.id.clone(), item.clone()),
            }
        )
        .await
        .unwrap()
    );
    let room = svc.room(&id).await.unwrap();
    let tick = {
        let mut party = room.lock().await;
        let now = Instant::now();
        let session = party.session.as_mut().unwrap();
        session.base_seconds = 1500.0;
        session.base_timestamp = now;
        PartyService::connected_playback_snapshots(&party, now)
    };
    PartyService::record_playback(&ctx.playback, tick).await;
    assert_eq!(
        playback_row(&ctx, &alice.id, &item).await.position_seconds,
        1500.0
    );
    assert!(
        ctx.playback
            .get_state(bob.id, item, true, None)
            .await
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn party_seat_fences_out_of_order_ticks_solo_completion_and_obsolete_disconnects() {
    let ctx = ctx().await;
    let alice = test_support::seed_user(&ctx.handle, "alice", true).await;
    let bob = test_support::seed_user(&ctx.handle, "bob", true).await;
    let (_, item) = seed_item(&ctx, "/movies/ordered.mkv").await;
    let svc = ctx.service(FakeOps::default());
    let actor = admin_actor(&alice.id);
    let id = svc.create(&actor, item.clone()).await.unwrap().id;
    svc.join(&admin_actor(&bob.id), &id).await.unwrap();
    let old = svc
        .connect_seat(&id, &alice.id, &ctx.playback)
        .await
        .unwrap()
        .unwrap();
    assert!(svc.note_connect(&id, &bob.id, &ctx.playback).await);
    svc.start(&actor, &id, &ctx.stream, &ctx.playback, &ctx.events)
        .await
        .unwrap();
    let room = svc.room(&id).await.unwrap();
    let capture = async |position: f64| {
        let mut p = room.lock().await;
        let now = Instant::now();
        let session = p.session.as_mut().unwrap();
        session.base_seconds = position;
        session.base_timestamp = now;
        PartyService::connected_playback_snapshots(&p, now)
    };
    let early = capture(1500.0).await;
    PartyService::record_playback(&ctx.playback, capture(900.0).await).await;
    PartyService::record_playback(&ctx.playback, early).await;
    assert_eq!(
        playback_row(&ctx, &alice.id, &item).await.position_seconds,
        900.0
    );
    let delayed = capture(2100.0).await;
    ctx.playback
        .update_position(alice.id.clone(), item.clone(), 7100.0, 7200.0, true, None)
        .await
        .unwrap();
    PartyService::record_playback(&ctx.playback, delayed).await;
    svc.heartbeat_tick(Instant::now() + Duration::from_secs(12), &ctx.playback)
        .await;
    svc.note_disconnect(&id, &alice.id, &ctx.playback).await;
    assert!(svc.note_connect(&id, &alice.id, &ctx.playback).await);
    svc.leave(&actor, &id, &ctx.playback).await.unwrap();
    let done = playback_row(&ctx, &alice.id, &item).await;
    assert!(done.completed);
    assert_eq!(done.position_seconds, 7100.0);
    assert!(playback_row(&ctx, &bob.id, &item).await.position_seconds >= 2100.0);
    svc.join(&actor, &id).await.unwrap();
    let retired_anchor = {
        let p = room.lock().await;
        let seat = p.seats.iter().find(|s| s.user_id == alice.id).unwrap();
        PartyService::seat_playback_snapshot(&p, seat, Instant::now()).unwrap()
    };
    svc.leave(&actor, &id, &ctx.playback).await.unwrap();
    svc.join(&actor, &id).await.unwrap();
    assert!(svc.note_connect(&id, &alice.id, &ctx.playback).await);
    svc.disconnect_seat(&id, &alice.id, &ctx.playback, Some(old))
        .await;
    assert!(
        room.lock()
            .await
            .seats
            .iter()
            .any(|s| s.user_id == alice.id && s.connected())
    );
    PartyService::record_playback(&ctx.playback, capture(2500.0).await).await;
    let replay = playback_row(&ctx, &alice.id, &item).await;
    assert!(!replay.completed);
    assert_eq!(replay.play_count, 1);
    PartyService::begin_playback(&ctx.playback, vec![retired_anchor]).await;
    assert_eq!(
        playback_row(&ctx, &alice.id, &item).await.position_seconds,
        2500.0
    );
    PartyService::record_playback(&ctx.playback, capture(2600.0).await).await;
    assert_eq!(
        playback_row(&ctx, &alice.id, &item).await.position_seconds,
        2600.0
    );
}

#[tokio::test]
async fn party_heartbeat_checkpoints_at_ten_seconds_and_marks_completion() {
    let ctx = ctx().await;
    let alice = test_support::seed_user(&ctx.handle, "alice", true).await;
    let (_lib, item) = seed_item(&ctx, "/movies/party_hb_status.mkv").await;
    use mariner_db::models::playback_state::{self, PlaybackChange, PlaybackMutation};
    ctx.playback
        .update_position(alice.id.clone(), item.clone(), 7100.0, 7200.0, true, None)
        .await
        .unwrap();
    assert!(
        playback_state::compare_and_set(
            &ctx.handle,
            PlaybackMutation {
                expected_revision: 1,
                receipt: None,
                change: PlaybackChange::Reset(alice.id.clone(), item.clone()),
            }
        )
        .await
        .unwrap()
    );

    let svc = ctx.service(FakeOps::default());
    let party = svc
        .create(&admin_actor(&alice.id), item.clone())
        .await
        .unwrap();
    let party_id = party.id;
    assert!(svc.note_connect(&party_id, &alice.id, &ctx.playback).await);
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
        let room = rooms.get(&party_id).unwrap().clone();
        let mut p = room.lock().await;
        let session = p.session.as_mut().unwrap();
        session.base_seconds = 7_000.0;
        session.base_timestamp = Instant::now();
    }
    let t0 = Instant::now();

    // Within the checkpoint interval nothing is written.
    svc.heartbeat_tick(t0 + Duration::from_secs(5), &ctx.playback)
        .await;
    let row = playback_row(&ctx, &alice.id, &item).await;
    assert_eq!(row.position_seconds, 0.0);
    assert!(!row.completed);
    assert_eq!(row.play_count, 1, "party begin preserves pre-reset plays");

    // At the cadence, the authoritative clock crosses 95% and completes the row.
    svc.heartbeat_tick(t0 + Duration::from_secs(11), &ctx.playback)
        .await;
    let row = playback_row(&ctx, &alice.id, &item).await;
    assert!(row.position_seconds > 7_000.0);
    assert!(row.completed, "checkpoint marks the item completed");
    assert_eq!(row.play_count, 2);
    svc.heartbeat_tick(t0 + Duration::from_secs(22), &ctx.playback)
        .await;
    let stats = playback_state::stats_for_user(&ctx._db.pool, alice.id)
        .await
        .unwrap();
    assert_eq!((stats.total_plays, stats.total_watched_seconds), (2, 14400));
}

#[tokio::test]
async fn failed_recovery_snapshots_connected_seats_before_removing_the_room() {
    let ctx = ctx().await;
    let alice = test_support::seed_user(&ctx.handle, "alice", true).await;
    let (_lib, item) = seed_item(&ctx, "/movies/party_fail.mkv").await;

    // One initial mint succeeds; every recovery attempt fails hard.
    let ops = FakeOps {
        starts_allowed: Arc::new(StdMutex::new(1)),
        fail_hard: Arc::new(StdMutex::new(true)),
        ..Default::default()
    };
    let svc = ctx.service(ops.clone());
    let party = svc
        .create(&admin_actor(&alice.id), item.clone())
        .await
        .unwrap();
    let party_id = party.id;
    assert!(svc.note_connect(&party_id, &alice.id, &ctx.playback).await);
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
        let room = rooms.get(&party_id).unwrap().clone();
        let mut p = room.lock().await;
        let session = p.session.as_mut().unwrap();
        session.base_seconds = 3_000.0;
        session.base_timestamp = Instant::now();
    }
    // Simulate the shared session disappearing so the sweep tries to recover.
    ops.live.lock().unwrap().clear();

    let mut sweeps = 0;
    while ctx.registry.room_exists(&party_id).await {
        svc.sweep_tick(Instant::now(), &ctx.stream, &ctx.playback, &ctx.events)
            .await;
        sweeps += 1;
        assert!(sweeps <= 6, "recovery ceiling must end the room");
    }
    let row = playback_row(&ctx, &alice.id, &item).await;
    assert!(
        row.position_seconds >= 3_000.0,
        "teardown snapshots connected seats, got {}",
        row.position_seconds
    );
}
