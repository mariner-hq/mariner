//! Watch-together party endpoints.
//!
//! Server-authoritative rooms: create/list/get/join/ready/start/control/leave
//! and the player's room chat over plain JSON, plus a **per-party SSE stream**
//! (`GET /parties/{id}/events`) that delivers only this room's events to
//! current participants. The room channel is deliberately separate from the
//! viewer-scoped domain-event stream — party transport state must reach
//! participants only (server-side membership, not UI filtering).
//!
//! The SSE endpoint is also the seat's **liveness signal**: a new connection
//! from a seated user reconnects their seat (clearing the disconnect grace),
//! and a closed connection decrements the seat's connection counter (§7.6 of
//! the plan). The client never POSTs join to recover from a blip.

use std::convert::Infallible;
use std::pin::Pin;
use std::task::{Context, Poll};

use crate::error::ApiError;
use crate::middleware::AuthUser;
use crate::routes::dto::{PartyDetailResponse, PartySummaryResponse};
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::sse::{Event as SseEvent, KeepAlive, Sse};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures::stream::Stream;
use mariner_core::events::{EventBus, EventEnvelope};
use mariner_core::parental::ContentRestriction;
use mariner_core::services::{
    PartyActor, PartyChatKind, PartyControl, PartyService, PlaybackService, StreamService,
};
use mariner_core::{ItemId, PartyId, UserId};
use serde::Deserialize;
use tokio::sync::broadcast;
use utoipa::ToSchema;

// Used in #[utoipa::path] — not referenced in non-macro Rust code.
#[allow(unused_imports)]
use crate::error::ErrorBody;

/// Routes for watch-together parties.
pub fn router() -> Router<crate::AppState> {
    Router::new()
        .route("/api/v1/parties", get(list_parties).post(create_party))
        .route("/api/v1/parties/:id", get(get_party))
        .route("/api/v1/parties/:id/join", post(join_party))
        .route("/api/v1/parties/:id/ready", post(set_ready))
        .route("/api/v1/parties/:id/start", post(start_party))
        .route("/api/v1/parties/:id/control", post(control_party))
        .route("/api/v1/parties/:id/chat", post(chat_party))
        .route("/api/v1/parties/:id/leave", post(leave_party))
        .route("/api/v1/parties/:id/events", get(party_events))
}

/// Build the actor context from the authenticated session — the same
/// restriction derivation (PIN override included) every streaming route uses.
fn actor_for(auth: &AuthUser) -> PartyActor {
    PartyActor {
        user_id: auth.id(),
        is_admin: auth.is_admin(),
        // The party's identity source is the viewer profile, not the account
        // credential: a renamed profile or chosen avatar must show in the
        // lobby/seat stack/chat.
        display_name: auth.profile.display_name.clone(),
        avatar_key: auth.profile.avatar_key.clone(),
        restriction: ContentRestriction::for_session(
            auth.is_admin(),
            auth.profile.max_content_rating.as_deref(),
            auth.pin_override_active,
        ),
    }
}

/// Request body for `POST /parties`.
#[derive(Debug, Deserialize, ToSchema)]
pub struct CreatePartyRequest {
    item_id: String,
}

/// Request body for `POST /parties/{id}/ready`.
#[derive(Debug, Deserialize, ToSchema)]
pub struct ReadyRequest {
    ready: bool,
}

/// Transport-control action (any participant, last writer wins).
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case", tag = "action")]
pub enum ControlAction {
    Play,
    Pause,
    Seek { position: f64 },
}

impl From<ControlAction> for PartyControl {
    fn from(action: ControlAction) -> Self {
        match action {
            ControlAction::Play => PartyControl::Play,
            ControlAction::Pause => PartyControl::Pause,
            ControlAction::Seek { position } => PartyControl::Seek { position },
        }
    }
}

/// Chat kind — a text message or a reaction emoji.
#[derive(Debug, Clone, Copy, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum ChatKindDto {
    Text,
    Reaction,
}

impl From<ChatKindDto> for PartyChatKind {
    fn from(kind: ChatKindDto) -> Self {
        match kind {
            ChatKindDto::Text => PartyChatKind::Text,
            ChatKindDto::Reaction => PartyChatKind::Reaction,
        }
    }
}

/// Request body for `POST /parties/{id}/chat` — a text message, or a reaction
/// whose body must be one of the whitelisted emoji (server-enforced).
#[derive(Debug, Deserialize, ToSchema)]
pub struct ChatRequest {
    kind: ChatKindDto,
    body: String,
}

/// Start a watch-together session for an item. The party starts in a Lobby —
/// no HLS session is minted until Start.
#[utoipa::path(
    post,
    path = "/api/v1/parties",
    request_body = CreatePartyRequest,
    responses(
        (status = 200, description = "Party created (lobby state)", body = PartyDetailResponse),
        (status = 401, description = "Unauthorized", body = ErrorBody),
        (status = 404, description = "Item not found or not viewable", body = ErrorBody),
        (status = 422, description = "Item cannot be watched together", body = ErrorBody),
    ),
    tag = "party"
)]
pub async fn create_party(
    State(party): State<PartyService>,
    auth: AuthUser,
    Json(body): Json<CreatePartyRequest>,
) -> Result<Json<PartyDetailResponse>, ApiError> {
    let view = party
        .create(&actor_for(&auth), ItemId::parse_str(&body.item_id)?)
        .await?;
    Ok(Json(PartyDetailResponse::from_view(&view)))
}

/// Parties the caller can join (their item is visible to them), any state.
#[utoipa::path(
    get,
    path = "/api/v1/parties",
    responses(
        (status = 200, description = "Visible parties", body = Vec<PartySummaryResponse>),
        (status = 401, description = "Unauthorized", body = ErrorBody),
    ),
    tag = "party"
)]
pub async fn list_parties(
    State(party): State<PartyService>,
    auth: AuthUser,
) -> Result<Json<Vec<PartySummaryResponse>>, ApiError> {
    let summaries = party.list(&actor_for(&auth)).await;
    Ok(Json(
        summaries
            .iter()
            .map(PartySummaryResponse::from_summary)
            .collect(),
    ))
}

/// Party detail — visible to anyone who can see the item (the lobby is a
/// view; non-members may inspect and join).
#[utoipa::path(
    get,
    path = "/api/v1/parties/{id}",
    params(("id" = String, Path, description = "Party id")),
    responses(
        (status = 200, description = "Party detail", body = PartyDetailResponse),
        (status = 401, description = "Unauthorized", body = ErrorBody),
        (status = 404, description = "Party or item not found", body = ErrorBody),
    ),
    tag = "party"
)]
pub async fn get_party(
    State(party): State<PartyService>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<Json<PartyDetailResponse>, ApiError> {
    let view = party
        .get(&actor_for(&auth), &PartyId::parse_str(&id)?)
        .await?;
    Ok(Json(PartyDetailResponse::from_view(&view)))
}

/// Join a party (Lobby or Live — a Live join lands at the current position).
#[utoipa::path(
    post,
    path = "/api/v1/parties/{id}/join",
    params(("id" = String, Path, description = "Party id")),
    responses(
        (status = 200, description = "Joined — updated party detail", body = PartyDetailResponse),
        (status = 401, description = "Unauthorized", body = ErrorBody),
        (status = 409, description = "Already in this party on another device / party full", body = ErrorBody),
        (status = 404, description = "Party or item not found", body = ErrorBody),
    ),
    tag = "party"
)]
pub async fn join_party(
    State(party): State<PartyService>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<Json<PartyDetailResponse>, ApiError> {
    let view = party
        .join(&actor_for(&auth), &PartyId::parse_str(&id)?)
        .await?;
    Ok(Json(PartyDetailResponse::from_view(&view)))
}

/// Flip the caller's ready state (lobby ready gate).
#[utoipa::path(
    post,
    path = "/api/v1/parties/{id}/ready",
    request_body = ReadyRequest,
    params(("id" = String, Path, description = "Party id")),
    responses(
        (status = 200, description = "Ready state updated", body = PartyDetailResponse),
        (status = 401, description = "Unauthorized", body = ErrorBody),
        (status = 403, description = "Not a participant", body = ErrorBody),
        (status = 404, description = "Party not found", body = ErrorBody),
    ),
    tag = "party"
)]
pub async fn set_ready(
    State(party): State<PartyService>,
    auth: AuthUser,
    Path(id): Path<String>,
    Json(body): Json<ReadyRequest>,
) -> Result<Json<PartyDetailResponse>, ApiError> {
    let view = party
        .set_ready(&actor_for(&auth), &PartyId::parse_str(&id)?, body.ready)
        .await?;
    Ok(Json(PartyDetailResponse::from_view(&view)))
}

/// Start playback: bulk re-check every seat's access, mint the shared HLS
/// session, flip Lobby → Live. Any participant may start.
#[utoipa::path(
    post,
    path = "/api/v1/parties/{id}/start",
    params(("id" = String, Path, description = "Party id")),
    responses(
        (status = 200, description = "Started — party is live", body = PartyDetailResponse),
        (status = 401, description = "Unauthorized", body = ErrorBody),
        (status = 409, description = "Already started / participant lost access", body = ErrorBody),
        (status = 503, description = "Transcode slot busy", body = ErrorBody),
    ),
    tag = "party"
)]
pub async fn start_party(
    State(party): State<PartyService>,
    State(stream): State<StreamService>,
    State(playback): State<PlaybackService>,
    State(events): State<EventBus>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<Json<PartyDetailResponse>, ApiError> {
    let party_id = PartyId::parse_str(&id)?;
    let view = party
        .start(&actor_for(&auth), &party_id, &stream, &playback, &events)
        .await?;
    Ok(Json(PartyDetailResponse::from_view(&view)))
}

/// Transport control (play/pause/seek) — applied to the server timeline and
/// broadcast to the room. Any participant; last writer wins.
#[utoipa::path(
    post,
    path = "/api/v1/parties/{id}/control",
    request_body = ControlAction,
    params(("id" = String, Path, description = "Party id")),
    responses(
        (status = 204, description = "Control applied and broadcast"),
        (status = 401, description = "Unauthorized", body = ErrorBody),
        (status = 403, description = "Not a participant", body = ErrorBody),
        (status = 404, description = "Party not found", body = ErrorBody),
        (status = 409, description = "Conflict — party ended, or the caller lost access to the item", body = ErrorBody),
    ),
    tag = "party"
)]
pub async fn control_party(
    State(party): State<PartyService>,
    State(stream): State<StreamService>,
    State(playback): State<PlaybackService>,
    State(events): State<EventBus>,
    auth: AuthUser,
    Path(id): Path<String>,
    Json(action): Json<ControlAction>,
) -> Result<StatusCode, ApiError> {
    let party_id = PartyId::parse_str(&id)?;
    party
        .control(
            &actor_for(&auth),
            &party_id,
            action.into(),
            &stream,
            &playback,
            &events,
        )
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Room chat (player surface, Live rooms only): a text message or a reaction
/// from any participant. Throw-away — messages ride the room channel as
/// `party.chat` events and die with the party.
#[utoipa::path(
    post,
    path = "/api/v1/parties/{id}/chat",
    request_body = ChatRequest,
    params(("id" = String, Path, description = "Party id")),
    responses(
        (status = 204, description = "Message broadcast to the room"),
        (status = 401, description = "Unauthorized", body = ErrorBody),
        (status = 403, description = "Not a participant", body = ErrorBody),
        (status = 404, description = "Party not found", body = ErrorBody),
        (status = 409, description = "Conflict — party not live", body = ErrorBody),
        (status = 422, description = "Empty/too-long message, or a reaction not in the whitelist", body = ErrorBody),
        (status = 429, description = "Sending too quickly", body = ErrorBody),
    ),
    tag = "party"
)]
pub async fn chat_party(
    State(party): State<PartyService>,
    auth: AuthUser,
    Path(id): Path<String>,
    Json(body): Json<ChatRequest>,
) -> Result<StatusCode, ApiError> {
    let party_id = PartyId::parse_str(&id)?;
    party
        .send_chat(&actor_for(&auth), &party_id, body.kind.into(), body.body)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Leave the party. Removing the last seat tears the room down (and, if Live,
/// ends the shared session) immediately.
#[utoipa::path(
    post,
    path = "/api/v1/parties/{id}/leave",
    params(("id" = String, Path, description = "Party id")),
    responses(
        (status = 204, description = "Left the party"),
        (status = 401, description = "Unauthorized", body = ErrorBody),
        (status = 403, description = "Not a participant", body = ErrorBody),
        (status = 404, description = "Party not found", body = ErrorBody),
    ),
    tag = "party"
)]
pub async fn leave_party(
    State(party): State<PartyService>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    party
        .leave(&actor_for(&auth), &PartyId::parse_str(&id)?)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Per-party SSE stream: this room's events, delivered only to current
/// participants. The connection is the seat's liveness signal — establish
/// reconnects an away seat, close starts the disconnect grace (§7.6).
#[utoipa::path(
    get,
    path = "/api/v1/parties/{id}/events",
    params(("id" = String, Path, description = "Party id")),
    responses(
        (status = 200, description = "Server-sent event stream", content_type = "text/event-stream"),
        (status = 401, description = "Unauthorized", body = ErrorBody),
        (status = 404, description = "Party not found or not a participant", body = ErrorBody),
    ),
    tag = "party"
)]
pub async fn party_events(
    State(party): State<PartyService>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<Sse<PartyEventStream>, ApiError> {
    let party_id = PartyId::parse_str(&id)?;
    let user_id = auth.id();
    // Membership gate + reconnect signal in one call: an away seat flips
    // back to connected; `false` means no seat / no room → 404 (same
    // no-existence-leak stance as the HLS serving gate).
    if !party.note_connect(&party_id, &user_id).await {
        return Err(ApiError::NotFound("party not found".into()));
    }
    let Some(rx) = party.room_receiver(&party_id).await else {
        // The room was torn down between the connect and the subscribe.
        party.note_disconnect(&party_id, &user_id).await;
        return Err(ApiError::NotFound("party not found".into()));
    };
    Ok(
        Sse::new(PartyEventStream::new(rx, party, party_id, user_id))
            .keep_alive(KeepAlive::default()),
    )
}

/// Which end-state the room stream is in (mirror of `routes/events.rs`).
enum StreamState {
    Receiving(broadcast::Receiver<EventEnvelope>),
    Ended,
}

/// The room-event stream. Carries the cleanup so the seat's connection
/// counter is decremented when the stream ends for ANY reason — lag-close,
/// client disconnect, or the room itself ending.
pub struct PartyEventStream {
    inner: Pin<Box<dyn Stream<Item = Result<SseEvent, Infallible>> + Send>>,
    cleanup: Option<PartyCleanup>,
}

struct PartyCleanup {
    party: PartyService,
    party_id: PartyId,
    user_id: UserId,
    /// Disarmed once the cleanup task has been spawned (Drop runs once).
    spawned: bool,
}

impl PartyEventStream {
    fn new(
        rx: broadcast::Receiver<EventEnvelope>,
        party: PartyService,
        party_id: PartyId,
        user_id: UserId,
    ) -> Self {
        // The stream serves CURRENT participants only. Every eviction (seat
        // grace, entitlement sweep, connect gate, leave) broadcasts a
        // `party.updated`, so this check ends an evicted seat's connection at
        // the next room event — the broadcast sender outlives the seat, and
        // without the re-check a revoked member would keep receiving the
        // room's telemetry (position heartbeats, pause state) until the room
        // itself died.
        let registry = party.registry();
        let stream_party_id = party_id.clone();
        let stream_user_id = user_id.clone();
        let stream = futures::stream::unfold(StreamState::Receiving(rx), move |state| {
            let registry = registry.clone();
            let party_id = stream_party_id.clone();
            let user_id = stream_user_id.clone();
            async move {
                let StreamState::Receiving(mut rx) = state else {
                    return None;
                };
                match rx.recv().await {
                    Ok(envelope) => {
                        // The stream serves CURRENT participants only, and the
                        // broadcast sender outlives a seat — so an eviction
                        // (leave, sweep) must end the stream at the next room
                        // event instead of forwarding the room's telemetry to a
                        // departed member. The terminal `party.ended` is the
                        // exception: it is broadcast exactly as the room is
                        // removed, membership is moot for everyone, and the
                        // re-check would swallow it (the room is already gone
                        // by the time the receiver pulls it) — leaving clients
                        // to discover the removal via 404 and show the
                        // eviction overlay instead of playing out the tail
                        //
                        if envelope.name != "party.ended"
                            && !registry.contains_participant(&party_id, &user_id).await
                        {
                            return None;
                        }
                        let event = SseEvent::default()
                            .data(envelope.payload)
                            .event(envelope.name);
                        Some((Ok::<_, Infallible>(event), StreamState::Receiving(rx)))
                    }
                    Err(broadcast::error::RecvError::Lagged(skipped)) => {
                        let event = SseEvent::default()
                            .event("error")
                            .data(format!("lagged behind by {skipped} events; reconnect"));
                        Some((Ok::<_, Infallible>(event), StreamState::Ended))
                    }
                    Err(broadcast::error::RecvError::Closed) => None,
                }
            }
        });
        Self {
            inner: Box::pin(stream),
            cleanup: Some(PartyCleanup {
                party,
                party_id,
                user_id,
                spawned: false,
            }),
        }
    }
}

impl Drop for PartyEventStream {
    fn drop(&mut self) {
        if let Some(cleanup) = self.cleanup.take()
            && !cleanup.spawned
        {
            // The seat's connection is gone — start its disconnect grace
            // (no-op when the seat/room is already gone). Fire-and-forget:
            // Drop cannot await, and the room state outlives this
            // connection by design.
            tokio::spawn(async move {
                cleanup
                    .party
                    .note_disconnect(&cleanup.party_id, &cleanup.user_id)
                    .await;
            });
        }
    }
}

impl Stream for PartyEventStream {
    type Item = Result<SseEvent, Infallible>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.inner.as_mut().poll_next(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::create_router;
    use crate::test_helpers::body_json;
    use axum::body::Body;
    use axum::http::{Request, StatusCode, header};
    use futures::StreamExt;
    use futures::future::BoxFuture;
    use mariner_core::LibraryType;
    use mariner_core::services::{
        HlsServiceError, HlsSessionInfo, HlsSessionOptions, PartySessionOps, PlaybackRequest,
        StartedHlsSession,
    };
    use mariner_core::test_support;
    use mariner_core::write_actor::WriteActorHandle;
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};
    use tower::util::ServiceExt;

    // -- Fake session ops (no ffmpeg needed for the party surface) -------------

    struct FakeOps;

    impl PartySessionOps for FakeOps {
        fn start_playback_session<'a>(
            &'a self,
            _stream: &'a StreamService,
            _playback: &'a PlaybackService,
            _events: &'a EventBus,
            _request: PlaybackRequest,
            options: HlsSessionOptions,
        ) -> BoxFuture<'a, Result<StartedHlsSession, HlsServiceError>> {
            Box::pin(async move {
                Ok(StartedHlsSession {
                    info: HlsSessionInfo {
                        session_id: "party-session-1".to_string(),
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
            _session_id: &'a str,
            _user_id: &'a UserId,
            _is_admin: bool,
        ) -> BoxFuture<'a, Result<(), HlsServiceError>> {
            Box::pin(async { Ok(()) })
        }

        fn session_completed<'a>(&'a self, _session_id: &'a str) -> BoxFuture<'a, Option<bool>> {
            Box::pin(async { None })
        }

        fn prune_party_permit<'a>(&'a self, _party_id: &'a PartyId) -> BoxFuture<'a, ()> {
            Box::pin(async {})
        }
    }

    /// Like [`FakeOps`], but reports the session COMPLETED once the flag flips
    /// — the end-of-item state the sweep's health pass must leave alone under
    ///  1S (FakeOps always reports `None`, i.e. still running).
    #[derive(Clone)]
    struct EndOfItemOps(Arc<Mutex<bool>>);

    impl PartySessionOps for EndOfItemOps {
        fn start_playback_session<'a>(
            &'a self,
            _stream: &'a StreamService,
            _playback: &'a PlaybackService,
            _events: &'a EventBus,
            _request: PlaybackRequest,
            options: HlsSessionOptions,
        ) -> BoxFuture<'a, Result<StartedHlsSession, HlsServiceError>> {
            Box::pin(async move {
                Ok(StartedHlsSession {
                    info: HlsSessionInfo {
                        session_id: "party-session-1".to_string(),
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
            _session_id: &'a str,
            _user_id: &'a UserId,
            _is_admin: bool,
        ) -> BoxFuture<'a, Result<(), HlsServiceError>> {
            Box::pin(async { Ok(()) })
        }

        fn session_completed<'a>(&'a self, _session_id: &'a str) -> BoxFuture<'a, Option<bool>> {
            let completed = *self.0.lock().unwrap();
            Box::pin(async move { Some(completed) })
        }

        fn prune_party_permit<'a>(&'a self, _party_id: &'a PartyId) -> BoxFuture<'a, ()> {
            Box::pin(async {})
        }
    }

    // -- Fixtures -----------------------------------------------------------------

    struct Ctx {
        _db: test_support::TestDb,
        handle: WriteActorHandle,
        state: crate::AppState,
    }

    async fn ctx() -> Ctx {
        let db = test_support::test_db().await;
        let handle = db.handle.clone();
        let mut state =
            crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
        // Route-level tests exercise the party surface; the shared-HLS ops are
        // faked so no ffmpeg is needed. The registry stays state's own, so the
        // HLS serving-gate wiring remains coherent. Presence events keep their
        // AppState wiring (route tests that publish to the viewer feed read
        // them from the same channel the /api/v1/events route fans out).
        let registry = state.party_service.registry();
        state.party_service = PartyService::new(db.pool.clone(), registry)
            .with_chat_cooldowns(
                std::time::Duration::from_secs(60),
                std::time::Duration::from_secs(60),
            )
            .with_session_ops(FakeOps)
            .with_presence_events(state.event_broadcast.clone());
        Ctx {
            _db: db,
            handle,
            state,
        }
    }

    async fn seed_party_item(ctx: &Ctx) -> ItemId {
        let lib = test_support::seed_library(&ctx.handle, "PartyLib", LibraryType::Movie, "").await;
        let item = test_support::seed_media_item(&ctx.handle, &lib.id, "/movies/party.mkv").await;
        test_support::seed_media_metadata(&ctx.handle, &item.id, "Party Movie").await;
        item.id
    }

    async fn seed_user_token(ctx: &Ctx, username: &str, is_admin: bool) -> (UserId, String) {
        let user = test_support::seed_user(&ctx.handle, username, is_admin).await;
        let session = test_support::seed_session(&ctx.handle, &user.id).await;
        (user.id, session.token)
    }

    fn cookie(token: &str) -> String {
        format!("mariner_session={token}")
    }

    async fn post(
        state: &crate::AppState,
        uri: &str,
        token: &str,
        body: serde_json::Value,
    ) -> axum::response::Response {
        let app = create_router(state.clone(), Vec::new());
        app.oneshot(
            Request::builder()
                .method("POST")
                .uri(uri)
                .header(header::COOKIE, cookie(token))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap()
    }

    async fn get(state: &crate::AppState, uri: &str, token: &str) -> axum::response::Response {
        let app = create_router(state.clone(), Vec::new());
        app.oneshot(
            Request::builder()
                .method("GET")
                .uri(uri)
                .header(header::COOKIE, cookie(token))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap()
    }

    // -- Tests ----------------------------------------------------------------------

    #[tokio::test]
    async fn create_requires_auth_and_visibility() {
        let ctx = ctx().await;
        let item = seed_party_item(&ctx).await;
        let (alice, alice_tok) = seed_user_token(&ctx, "alice", true).await;
        let (_kid, kid_tok) = seed_user_token(&ctx, "kid", false).await;

        // Unauthenticated create → 401.
        let res = post(
            &ctx.state,
            "/api/v1/parties",
            "bogus",
            serde_json::json!({ "item_id": item }),
        )
        .await;
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);

        // A standard user without the library grant cannot create (404, no leak).
        let res = post(
            &ctx.state,
            "/api/v1/parties",
            &kid_tok,
            serde_json::json!({ "item_id": item }),
        )
        .await;
        assert_eq!(res.status(), StatusCode::NOT_FOUND);

        // Admin creates a lobby party with the creator seated.
        let res = post(
            &ctx.state,
            "/api/v1/parties",
            &alice_tok,
            serde_json::json!({ "item_id": item }),
        )
        .await;
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["state"], "lobby");
        assert_eq!(body["seats"].as_array().unwrap().len(), 1);
        assert_eq!(body["seats"][0]["user_id"], alice.to_string());
        assert_eq!(
            body["poster_url"],
            format!("/api/v1/items/{item}/images/poster")
        );

        // The ungranted user's list is empty; the admin's list shows it.
        let res = get(&ctx.state, "/api/v1/parties", &kid_tok).await;
        assert!(body_json(res).await.as_array().unwrap().is_empty());
        let res = get(&ctx.state, "/api/v1/parties", &alice_tok).await;
        let list = body_json(res).await;
        assert_eq!(list.as_array().unwrap().len(), 1);
        assert_eq!(list[0]["item_title"], "Party Movie");
    }

    #[tokio::test]
    async fn party_identity_comes_from_the_profile_not_the_account() {
        let ctx = ctx().await;
        let item = seed_party_item(&ctx).await;
        let (alice, alice_tok) = seed_user_token(&ctx, "alice", true).await;

        // Rename the profile and give it an avatar — the account credential
        // row is deliberately left as-is.
        let profile = ctx
            .state
            .profile_service
            .find_for_user(alice.clone())
            .await
            .expect("profile");
        ctx.state
            .profile_service
            .update_own_profile(profile.id.clone(), alice.clone(), "Noura", Some("7"))
            .await
            .expect("update profile");

        let res = post(
            &ctx.state,
            "/api/v1/parties",
            &alice_tok,
            serde_json::json!({ "item_id": item }),
        )
        .await;
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        // The seat stack and the creator label carry the PROFILE identity.
        assert_eq!(body["created_by"]["display_name"], "Noura");
        assert_eq!(body["created_by"]["avatar_key"], "7");
        assert_eq!(body["seats"][0]["display_name"], "Noura");
        assert_eq!(body["seats"][0]["avatar_key"], "7");
    }

    #[tokio::test]
    async fn chat_post_is_204_for_participants_and_gated_for_others() {
        let ctx = ctx().await;
        let item = seed_party_item(&ctx).await;
        let (_alice, alice_tok) = seed_user_token(&ctx, "alice", true).await;
        let (_mom, mom_tok) = seed_user_token(&ctx, "mom", true).await;
        let (_stranger, stranger_tok) = seed_user_token(&ctx, "stranger", true).await;

        let res = post(
            &ctx.state,
            "/api/v1/parties",
            &alice_tok,
            serde_json::json!({ "item_id": item }),
        )
        .await;
        let party_id = body_json(res).await["id"].as_str().unwrap().to_string();
        post(
            &ctx.state,
            &format!("/api/v1/parties/{party_id}/join"),
            &mom_tok,
            serde_json::json!({}),
        )
        .await;
        post(
            &ctx.state,
            &format!("/api/v1/parties/{party_id}/start"),
            &alice_tok,
            serde_json::json!({}),
        )
        .await;

        // A participant's text message is accepted (204, no body).
        let res = post(
            &ctx.state,
            &format!("/api/v1/parties/{party_id}/chat"),
            &mom_tok,
            serde_json::json!({ "kind": "text", "body": "أحبك ❤️" }),
        )
        .await;
        assert_eq!(res.status(), StatusCode::NO_CONTENT);
        // A reaction from the whitelist is accepted too.
        let res = post(
            &ctx.state,
            &format!("/api/v1/parties/{party_id}/chat"),
            &alice_tok,
            serde_json::json!({ "kind": "reaction", "body": "🔥" }),
        )
        .await;
        assert_eq!(res.status(), StatusCode::NO_CONTENT);
        // A NON-whitelisted reaction is a client mistake — 422.
        let res = post(
            &ctx.state,
            &format!("/api/v1/parties/{party_id}/chat"),
            &alice_tok,
            serde_json::json!({ "kind": "reaction", "body": "🍕" }),
        )
        .await;
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
        // Sending faster than the per-member cooldown — 429.
        let res = post(
            &ctx.state,
            &format!("/api/v1/parties/{party_id}/chat"),
            &alice_tok,
            serde_json::json!({ "kind": "text", "body": "too fast" }),
        )
        .await;
        assert_eq!(res.status(), StatusCode::TOO_MANY_REQUESTS);
        // A non-participant cannot chat (403, no membership leak).
        let res = post(
            &ctx.state,
            &format!("/api/v1/parties/{party_id}/chat"),
            &stranger_tok,
            serde_json::json!({ "kind": "text", "body": "hi" }),
        )
        .await;
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn join_then_duplicate_join_is_conflict_and_ready_flips() {
        let ctx = ctx().await;
        let item = seed_party_item(&ctx).await;
        let (_alice, alice_tok) = seed_user_token(&ctx, "alice", true).await;
        let (mom, mom_tok) = seed_user_token(&ctx, "mom", true).await;

        let res = post(
            &ctx.state,
            "/api/v1/parties",
            &alice_tok,
            serde_json::json!({ "item_id": item }),
        )
        .await;
        let party_id = body_json(res).await["id"].as_str().unwrap().to_string();

        let res = post(
            &ctx.state,
            &format!("/api/v1/parties/{party_id}/join"),
            &mom_tok,
            serde_json::json!({}),
        )
        .await;
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["seats"].as_array().unwrap().len(), 2);
        assert!(
            body["seats"]
                .as_array()
                .unwrap()
                .iter()
                .any(|s| s["user_id"] == mom.to_string())
        );

        // A second join from the same user is a 409 conflict (one seat per user).
        let res = post(
            &ctx.state,
            &format!("/api/v1/parties/{party_id}/join"),
            &mom_tok,
            serde_json::json!({}),
        )
        .await;
        assert_eq!(res.status(), StatusCode::CONFLICT);

        // Ready flips and is reflected.
        let res = post(
            &ctx.state,
            &format!("/api/v1/parties/{party_id}/ready"),
            &mom_tok,
            serde_json::json!({ "ready": true }),
        )
        .await;
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        let mom_seat = body["seats"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["user_id"] == mom.to_string())
            .unwrap();
        assert_eq!(mom_seat["ready"], true);
    }

    #[tokio::test]
    async fn start_live_then_control_guards_and_leave() {
        let ctx = ctx().await;
        let item = seed_party_item(&ctx).await;
        let (_alice, alice_tok) = seed_user_token(&ctx, "alice", true).await;
        let (_stranger, stranger_tok) = seed_user_token(&ctx, "stranger", true).await;

        let res = post(
            &ctx.state,
            "/api/v1/parties",
            &alice_tok,
            serde_json::json!({ "item_id": item }),
        )
        .await;
        let party_id = body_json(res).await["id"].as_str().unwrap().to_string();

        // Control before start → 409 (not playing).
        let res = post(
            &ctx.state,
            &format!("/api/v1/parties/{party_id}/control"),
            &alice_tok,
            serde_json::json!({ "action": "pause" }),
        )
        .await;
        assert_eq!(res.status(), StatusCode::CONFLICT);

        // Start → live with a transport + shared session.
        let res = post(
            &ctx.state,
            &format!("/api/v1/parties/{party_id}/start"),
            &alice_tok,
            serde_json::json!({}),
        )
        .await;
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["state"], "live");
        let transport = body["transport"].clone();
        assert_eq!(transport["playing"], true);
        assert_eq!(transport["session"]["session_id"], "party-session-1");

        // A non-participant cannot control → 403.
        let res = post(
            &ctx.state,
            &format!("/api/v1/parties/{party_id}/control"),
            &stranger_tok,
            serde_json::json!({ "action": "pause" }),
        )
        .await;
        assert_eq!(res.status(), StatusCode::FORBIDDEN);

        // Leave; a stranger who never joined cannot leave → 403.
        let res = post(
            &ctx.state,
            &format!("/api/v1/parties/{party_id}/leave"),
            &stranger_tok,
            serde_json::json!({}),
        )
        .await;
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
        let res = post(
            &ctx.state,
            &format!("/api/v1/parties/{party_id}/leave"),
            &alice_tok,
            serde_json::json!({}),
        )
        .await;
        assert_eq!(res.status(), StatusCode::NO_CONTENT);

        // The last leave removed the room.
        let res = get(
            &ctx.state,
            &format!("/api/v1/parties/{party_id}"),
            &alice_tok,
        )
        .await;
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn sse_delivers_room_events_to_participants_only() {
        let ctx = ctx().await;
        let item = seed_party_item(&ctx).await;
        let (_alice, alice_tok) = seed_user_token(&ctx, "alice", true).await;
        let (mom, mom_tok) = seed_user_token(&ctx, "mom", true).await;
        let (_stranger, stranger_tok) = seed_user_token(&ctx, "stranger", true).await;

        let res = post(
            &ctx.state,
            "/api/v1/parties",
            &alice_tok,
            serde_json::json!({ "item_id": item }),
        )
        .await;
        let party_id = body_json(res).await["id"].as_str().unwrap().to_string();
        post(
            &ctx.state,
            &format!("/api/v1/parties/{party_id}/join"),
            &mom_tok,
            serde_json::json!({}),
        )
        .await;
        post(
            &ctx.state,
            &format!("/api/v1/parties/{party_id}/start"),
            &alice_tok,
            serde_json::json!({}),
        )
        .await;

        // A non-participant gets 404 (no stream, no existence leak).
        let app = create_router(ctx.state.clone(), Vec::new());
        let res = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/parties/{party_id}/events"))
                    .header(header::COOKIE, cookie(&stranger_tok))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);

        // A participant connects and receives the room's transport events.
        let app = create_router(ctx.state.clone(), Vec::new());
        let res = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/parties/{party_id}/events"))
                    .header(header::COOKIE, cookie(&alice_tok))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(res.headers()["content-type"], "text/event-stream");
        let mut data = res.into_body().into_data_stream();

        // Pause via Mom — broadcast to the room.
        let res = post(
            &ctx.state,
            &format!("/api/v1/parties/{party_id}/control"),
            &mom_tok,
            serde_json::json!({ "action": "pause" }),
        )
        .await;
        assert_eq!(res.status(), StatusCode::NO_CONTENT);

        let chunk = tokio::time::timeout(std::time::Duration::from_secs(5), data.next())
            .await
            .expect("timed out waiting for the SSE event")
            .expect("stream ended before the event arrived")
            .expect("SSE body read error");
        let text = String::from_utf8_lossy(&chunk);
        assert!(text.contains("event: party.transport"), "got: {text}");
        assert!(text.contains("\"playing\":false"), "got: {text}");
        assert!(
            text.contains(&mom.to_string()),
            "paused_by names Mom: {text}"
        );
    }

    #[tokio::test]
    async fn sse_stream_ends_when_the_caller_is_no_longer_a_participant() {
        // The room channel serves CURRENT participants only: a seat that is
        // gone (leave, sweep eviction) must not keep receiving the room's
        // telemetry. The broadcast sender outlives the seat, so the stream
        // re-checks membership per event and ends.
        let ctx = ctx().await;
        let item = seed_party_item(&ctx).await;
        let (_alice, alice_tok) = seed_user_token(&ctx, "alice", true).await;
        let (_mom, mom_tok) = seed_user_token(&ctx, "mom", true).await;

        let res = post(
            &ctx.state,
            "/api/v1/parties",
            &alice_tok,
            serde_json::json!({ "item_id": item }),
        )
        .await;
        let party_id = body_json(res).await["id"].as_str().unwrap().to_string();
        post(
            &ctx.state,
            &format!("/api/v1/parties/{party_id}/join"),
            &mom_tok,
            serde_json::json!({}),
        )
        .await;
        post(
            &ctx.state,
            &format!("/api/v1/parties/{party_id}/start"),
            &alice_tok,
            serde_json::json!({}),
        )
        .await;

        // Alice connects and receives the room's events.
        let app = create_router(ctx.state.clone(), Vec::new());
        let res = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/parties/{party_id}/events"))
                    .header(header::COOKIE, cookie(&alice_tok))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let mut data = res.into_body().into_data_stream();

        // Alice leaves — her own seat-drop broadcast reaches her stream, and
        // the membership re-check ends it instead of forwarding the event.
        let res = post(
            &ctx.state,
            &format!("/api/v1/parties/{party_id}/leave"),
            &alice_tok,
            serde_json::json!({}),
        )
        .await;
        assert_eq!(res.status(), StatusCode::NO_CONTENT);

        let end = tokio::time::timeout(std::time::Duration::from_secs(5), data.next())
            .await
            .expect("timed out waiting for the stream to end");
        assert!(
            end.is_none(),
            "the departed member's stream must end, not keep receiving events"
        );

        // The room survives for Mom (leave only tears down the LAST seat).
        let res = post(
            &ctx.state,
            &format!("/api/v1/parties/{party_id}/leave"),
            &mom_tok,
            serde_json::json!({}),
        )
        .await;
        assert_eq!(res.status(), StatusCode::NO_CONTENT);
    }

    #[tokio::test]
    async fn sse_does_not_end_the_party_when_the_item_completes() {
        //  1S: the party ends by presence, never by encoder exit. When
        // the shared session's transcode finishes, the room stays alive — no
        // `party.ended` is broadcast, the member's stream keeps running, and
        // the room still resolves for everyone.
        let db = test_support::test_db().await;
        let handle = db.handle.clone();
        let mut state =
            crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
        let registry = state.party_service.registry();
        let completed = Arc::new(Mutex::new(false));
        state.party_service = PartyService::new(db.pool.clone(), registry)
            .with_session_ops(EndOfItemOps(completed.clone()))
            .with_presence_events(state.event_broadcast.clone());

        let lib = test_support::seed_library(&handle, "PartyLib", LibraryType::Movie, "").await;
        let item = test_support::seed_media_item(&handle, &lib.id, "/movies/party.mkv").await;
        test_support::seed_media_metadata(&handle, &item.id, "Party Movie").await;
        let alice = test_support::seed_user(&handle, "alice", true).await;
        let alice_session = test_support::seed_session(&handle, &alice.id).await;
        let mom = test_support::seed_user(&handle, "mom", true).await;
        let mom_session = test_support::seed_session(&handle, &mom.id).await;

        let res = post(
            &state,
            "/api/v1/parties",
            &alice_session.token,
            serde_json::json!({ "item_id": item.id }),
        )
        .await;
        let party_id = body_json(res).await["id"].as_str().unwrap().to_string();
        post(
            &state,
            &format!("/api/v1/parties/{party_id}/join"),
            &mom_session.token,
            serde_json::json!({}),
        )
        .await;
        post(
            &state,
            &format!("/api/v1/parties/{party_id}/start"),
            &alice_session.token,
            serde_json::json!({}),
        )
        .await;

        // Mom connects her room stream.
        let app = create_router(state.clone(), Vec::new());
        let res = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/parties/{party_id}/events"))
                    .header(header::COOKIE, cookie(&mom_session.token))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let mut data = res.into_body().into_data_stream();

        // The transcode finishes → the next sweep must leave the party alone.
        *completed.lock().unwrap() = true;
        let stream_svc = StreamService::new(db.pool.clone());
        let playback_svc = PlaybackService::new(db.pool.clone());
        let events = EventBus::new();
        state
            .party_service
            .sweep_tick(
                std::time::Instant::now(),
                &stream_svc,
                &playback_svc,
                &events,
            )
            .await;

        // The room still exists and is still live for the members.
        let detail = get(
            &state,
            &format!("/api/v1/parties/{party_id}"),
            &mom_session.token,
        )
        .await;
        assert_eq!(detail.status(), StatusCode::OK, "room survives completion");
        // No party.ended arrives on the member's stream within a short window.
        let chunk = tokio::time::timeout(std::time::Duration::from_millis(300), data.next()).await;
        match chunk {
            Err(_) => {}
            Ok(Some(Ok(bytes))) => {
                let text = String::from_utf8_lossy(&bytes);
                assert!(
                    !text.contains("party.ended"),
                    "no party.ended on completion — got: {text}"
                );
            }
            Ok(Some(Err(e))) => panic!("SSE read error: {e}"),
            Ok(None) => panic!("stream ended — the member's connection must stay open"),
        }
    }

    #[tokio::test]
    async fn sse_delivers_party_ended_when_the_re_mint_ceiling_ends_the_party() {
        // The per-event membership re-check must not swallow the terminal
        // `party.ended`: it is broadcast as the room is removed (the stream
        // failed past the re-mint ceiling), so by the time a connected
        // member's receiver pulls it the registry may no longer contain the
        // room. Dropping it would leave the client to discover the removal
        // via 404 and show the blocking eviction overlay instead of the
        // party-specific stream-failed surface.
        struct CeilingOps {
            starts: Arc<Mutex<usize>>,
        }
        impl PartySessionOps for CeilingOps {
            fn start_playback_session<'a>(
                &'a self,
                _stream: &'a StreamService,
                _playback: &'a PlaybackService,
                _events: &'a EventBus,
                _request: PlaybackRequest,
                options: HlsSessionOptions,
            ) -> BoxFuture<'a, Result<StartedHlsSession, HlsServiceError>> {
                let allowed = *self.starts.lock().unwrap();
                if allowed == 0 {
                    return Box::pin(async { Err(HlsServiceError::NoPlayableContent) });
                }
                *self.starts.lock().unwrap() -= 1;
                Box::pin(async move {
                    Ok(StartedHlsSession {
                        info: HlsSessionInfo {
                            session_id: "party-session-1".to_string(),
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
                _session_id: &'a str,
                _user_id: &'a UserId,
                _is_admin: bool,
            ) -> BoxFuture<'a, Result<(), HlsServiceError>> {
                Box::pin(async { Ok(()) })
            }

            fn session_completed<'a>(
                &'a self,
                _session_id: &'a str,
            ) -> BoxFuture<'a, Option<bool>> {
                // The session is always "gone" — every sweep tries to re-mint
                // and fails (a GENUINE encoder error past the initial start),
                // driving the retry ceiling. (Busy — a held slot — is
                // deferred, not ceiling-consuming; gauntlet M5.)
                Box::pin(async { None })
            }

            fn prune_party_permit<'a>(&'a self, _party_id: &'a PartyId) -> BoxFuture<'a, ()> {
                Box::pin(async {})
            }
        }

        let db = test_support::test_db().await;
        let handle = db.handle.clone();
        let mut state =
            crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
        let registry = state.party_service.registry();
        let starts = Arc::new(Mutex::new(1)); // only the Start mint succeeds
        state.party_service = PartyService::new(db.pool.clone(), registry)
            .with_session_ops(CeilingOps { starts })
            .with_presence_events(state.event_broadcast.clone());

        let lib = test_support::seed_library(&handle, "PartyLib", LibraryType::Movie, "").await;
        let item = test_support::seed_media_item(&handle, &lib.id, "/movies/party.mkv").await;
        test_support::seed_media_metadata(&handle, &item.id, "Party Movie").await;
        let alice = test_support::seed_user(&handle, "alice", true).await;
        let alice_session = test_support::seed_session(&handle, &alice.id).await;
        let mom = test_support::seed_user(&handle, "mom", true).await;
        let mom_session = test_support::seed_session(&handle, &mom.id).await;

        let res = post(
            &state,
            "/api/v1/parties",
            &alice_session.token,
            serde_json::json!({ "item_id": item.id }),
        )
        .await;
        let party_id = body_json(res).await["id"].as_str().unwrap().to_string();
        post(
            &state,
            &format!("/api/v1/parties/{party_id}/join"),
            &mom_session.token,
            serde_json::json!({}),
        )
        .await;
        post(
            &state,
            &format!("/api/v1/parties/{party_id}/start"),
            &alice_session.token,
            serde_json::json!({}),
        )
        .await;

        // Mom connects her room stream.
        let app = create_router(state.clone(), Vec::new());
        let res = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/parties/{party_id}/events"))
                    .header(header::COOKIE, cookie(&mom_session.token))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let mut data = res.into_body().into_data_stream();

        // Each sweep re-mint fails; past the retry ceiling the party ends
        // stream_failed (broadcast + room removal).
        let stream_svc = StreamService::new(db.pool.clone());
        let playback_svc = PlaybackService::new(db.pool.clone());
        let events = EventBus::new();
        let mut sweeps = 0;
        while state
            .party_service
            .registry()
            .room_exists(&PartyId::parse_str(&party_id).unwrap())
            .await
        {
            state
                .party_service
                .sweep_tick(
                    std::time::Instant::now(),
                    &stream_svc,
                    &playback_svc,
                    &events,
                )
                .await;
            sweeps += 1;
            assert!(sweeps <= 6, "party must end within the ceiling");
        }

        let chunk = tokio::time::timeout(std::time::Duration::from_secs(5), data.next())
            .await
            .expect("timed out waiting for party.ended")
            .expect("stream ended before party.ended arrived")
            .expect("SSE body read error");
        let text = String::from_utf8_lossy(&chunk);
        assert!(text.contains("event: party.ended"), "got: {text}");
        assert!(text.contains("\"reason\":\"stream_failed\""), "got: {text}");
    }

    #[tokio::test]
    async fn join_after_start_lands_live() {
        let ctx = ctx().await;
        let item = seed_party_item(&ctx).await;
        let (_alice, alice_tok) = seed_user_token(&ctx, "alice", true).await;
        let (_mom, mom_tok) = seed_user_token(&ctx, "mom", true).await;

        let res = post(
            &ctx.state,
            "/api/v1/parties",
            &alice_tok,
            serde_json::json!({ "item_id": item }),
        )
        .await;
        let party_id = body_json(res).await["id"].as_str().unwrap().to_string();
        post(
            &ctx.state,
            &format!("/api/v1/parties/{party_id}/start"),
            &alice_tok,
            serde_json::json!({}),
        )
        .await;

        let res = post(
            &ctx.state,
            &format!("/api/v1/parties/{party_id}/join"),
            &mom_tok,
            serde_json::json!({}),
        )
        .await;
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["state"], "live");
        // A Live join returns the transport so the joiner attaches at the
        // current position.
        assert!(body["transport"]["session"]["session_id"].is_string());
    }
}
