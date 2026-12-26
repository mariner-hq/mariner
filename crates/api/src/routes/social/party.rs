//! Watch-together party endpoints. Rooms are server-authoritative, and the
//! per-party SSE stream delivers only this room's events to current
//! participants and doubles as the seat's liveness signal.

use std::convert::Infallible;
use std::pin::Pin;
use std::sync::Arc;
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
use mariner_core::{ItemId, PartyId, SubtitleId, UserId};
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
        // Party identity comes from the viewer profile, not the account
        // credential, so a renamed profile or avatar shows in the lobby and chat.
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
    Seek {
        position: f64,
    },
    /// Select (or clear, with null) the embedded bitmap subtitle track burned
    /// into the shared HLS stream.
    SetSubtitle {
        track_id: Option<String>,
    },
}

impl ControlAction {
    fn into_party_control(self) -> Result<PartyControl, mariner_core::TypeError> {
        Ok(match self {
            ControlAction::Play => PartyControl::Play,
            ControlAction::Pause => PartyControl::Pause,
            ControlAction::Seek { position } => PartyControl::Seek { position },
            ControlAction::SetSubtitle { track_id } => PartyControl::SetSubtitle {
                track_id: track_id.as_deref().map(SubtitleId::parse_str).transpose()?,
            },
        })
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
        (status = 404, description = "Party or subtitle track not found", body = ErrorBody),
        (status = 409, description = "Conflict — party ended, or the caller lost access to the item", body = ErrorBody),
        (status = 422, description = "Subtitle track is not a burnable embedded bitmap track", body = ErrorBody),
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
            action.into_party_control()?,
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
    State(playback): State<PlaybackService>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    party
        .leave(&actor_for(&auth), &PartyId::parse_str(&id)?, &playback)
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
        (status = 500, description = "Failed to initialize the connection; retry the handshake", body = ErrorBody),
    ),
    tag = "party"
)]
pub async fn party_events(
    State(app): State<crate::AppState>,
    State(party): State<PartyService>,
    State(playback): State<PlaybackService>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<Sse<PartyEventStream>, ApiError> {
    let party_id = PartyId::parse_str(&id)?;
    let user_id = auth.id();
    // Denials hide membership; preparation errors use the standard sanitized mapping.
    let Some(connection) = party.connect_seat(&party_id, &user_id, &playback).await? else {
        return Err(ApiError::NotFound("party not found".into()));
    };
    let Some(rx) = party.room_receiver(&party_id).await else {
        // The room was torn down between the connect and the subscribe.
        party
            .disconnect_seat(&party_id, &user_id, &playback, Some(connection))
            .await;
        return Err(ApiError::NotFound("party not found".into()));
    };
    Ok(Sse::new(PartyEventStream::new(
        rx,
        party,
        playback,
        party_id,
        user_id,
        connection,
        app.shutdown.clone(),
    ))
    .keep_alive(KeepAlive::default()))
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
    cleanup: Arc<std::sync::Mutex<Option<PartyCleanup>>>,
}

struct PartyCleanup {
    connection: mariner_core::services::party::PartyConnection,
    party: PartyService,
    playback: PlaybackService,
    party_id: PartyId,
    user_id: UserId,
}

impl PartyEventStream {
    fn new(
        rx: broadcast::Receiver<EventEnvelope>,
        party: PartyService,
        playback: PlaybackService,
        party_id: PartyId,
        user_id: UserId,
        connection: mariner_core::services::party::PartyConnection,
        shutdown: tokio_util::sync::CancellationToken,
    ) -> Self {
        // The broadcast sender outlives a seat, so every eviction is checked
        // per event: without it a revoked member keeps receiving the room's
        // telemetry (heartbeats, pause state) until the room itself dies.
        let registry = party.registry();
        let stream_party_id = party_id.clone();
        let stream_user_id = user_id.clone();
        let cleanup = Arc::new(std::sync::Mutex::new(Some(PartyCleanup {
            connection,
            party,
            playback,
            party_id,
            user_id,
        })));
        let cleanup_stream = Arc::clone(&cleanup);
        let cancelled = Box::pin(shutdown.cancelled_owned());
        let stream = futures::stream::unfold(
            (StreamState::Receiving(rx), cancelled),
            move |(state, mut cancelled)| {
                let registry = registry.clone();
                let party_id = stream_party_id.clone();
                let user_id = stream_user_id.clone();
                let cleanup = Arc::clone(&cleanup_stream);
                async move {
                    let StreamState::Receiving(mut rx) = state else {
                        return None;
                    };
                    let received = tokio::select! {
                        biased;
                        _ = cancelled.as_mut() => {
                            // Shutdown: await the seat cleanup here so the HTTP drain
                            // completes only after the write-side cleanup is done.
                            let pending = cleanup
                                .lock()
                                .unwrap_or_else(|poisoned| poisoned.into_inner())
                                .take();
                            if let Some(c) = pending {
                                c.party
                                    .disconnect_seat(&c.party_id, &c.user_id, &c.playback,Some(c.connection))
                                    .await;
                            }
                            return None;
                        }
                        received = rx.recv() => received,
                    };
                    match received {
                        Ok(envelope) => {
                            // An eviction ends the stream at the next room event.
                            // `party.ended` is the exception: it is broadcast as
                            // the room is removed, so re-checking it would swallow
                            // it and leave clients with the eviction overlay.
                            if envelope.name != "party.ended"
                                && !registry.contains_participant(&party_id, &user_id).await
                            {
                                return None;
                            }
                            let event = SseEvent::default()
                                .data(envelope.payload)
                                .event(envelope.name);
                            Some((
                                Ok::<_, Infallible>(event),
                                (StreamState::Receiving(rx), cancelled),
                            ))
                        }
                        Err(broadcast::error::RecvError::Lagged(skipped)) => {
                            let event = SseEvent::default()
                                .event("error")
                                .data(format!("lagged behind by {skipped} events; reconnect"));
                            Some((Ok::<_, Infallible>(event), (StreamState::Ended, cancelled)))
                        }
                        Err(broadcast::error::RecvError::Closed) => None,
                    }
                }
            },
        );
        Self {
            inner: Box::pin(stream),
            cleanup,
        }
    }
}

impl Drop for PartyEventStream {
    fn drop(&mut self) {
        let pending = self
            .cleanup
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take();
        if let Some(cleanup) = pending {
            // Drop cannot await (client disconnect / room end), so the cleanup
            // is fire-and-forget; shutdown cancellation takes it inline above.
            tokio::spawn(async move {
                cleanup
                    .party
                    .disconnect_seat(
                        &cleanup.party_id,
                        &cleanup.user_id,
                        &cleanup.playback,
                        Some(cleanup.connection),
                    )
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
                        delivered_mode: "sdr".to_owned(),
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
                        delivered_mode: "sdr".to_owned(),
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
        // Shared-HLS ops are faked so no ffmpeg is needed, and the registry
        // stays state's own so the serving-gate wiring holds. Presence events
        // keep their AppState wiring so the /api/v1/events tests read one channel.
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

    #[tokio::test]
    async fn create_requires_auth_and_visibility() {
        let ctx = ctx().await;
        let item = seed_party_item(&ctx).await;
        let (alice, alice_tok) = seed_user_token(&ctx, "alice", true).await;
        let (_kid, kid_tok) = seed_user_token(&ctx, "kid", false).await;

        let res = post(
            &ctx.state,
            "/api/v1/parties",
            "bogus",
            serde_json::json!({ "item_id": item }),
        )
        .await;
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);

        let res = post(
            &ctx.state,
            "/api/v1/parties",
            &kid_tok,
            serde_json::json!({ "item_id": item }),
        )
        .await;
        assert_eq!(res.status(), StatusCode::NOT_FOUND);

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

        // Rename the profile only; the account credential row stays as-is.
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

        let res = post(
            &ctx.state,
            &format!("/api/v1/parties/{party_id}/chat"),
            &mom_tok,
            serde_json::json!({ "kind": "text", "body": "أحبك ❤️" }),
        )
        .await;
        assert_eq!(res.status(), StatusCode::NO_CONTENT);
        let res = post(
            &ctx.state,
            &format!("/api/v1/parties/{party_id}/chat"),
            &alice_tok,
            serde_json::json!({ "kind": "reaction", "body": "🔥" }),
        )
        .await;
        assert_eq!(res.status(), StatusCode::NO_CONTENT);
        let res = post(
            &ctx.state,
            &format!("/api/v1/parties/{party_id}/chat"),
            &alice_tok,
            serde_json::json!({ "kind": "reaction", "body": "🍕" }),
        )
        .await;
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let res = post(
            &ctx.state,
            &format!("/api/v1/parties/{party_id}/chat"),
            &alice_tok,
            serde_json::json!({ "kind": "text", "body": "too fast" }),
        )
        .await;
        assert_eq!(res.status(), StatusCode::TOO_MANY_REQUESTS);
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

        let res = post(
            &ctx.state,
            &format!("/api/v1/parties/{party_id}/join"),
            &mom_tok,
            serde_json::json!({}),
        )
        .await;
        assert_eq!(res.status(), StatusCode::CONFLICT);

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

        let res = post(
            &ctx.state,
            &format!("/api/v1/parties/{party_id}/control"),
            &alice_tok,
            serde_json::json!({ "action": "pause" }),
        )
        .await;
        assert_eq!(res.status(), StatusCode::CONFLICT);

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

        let res = post(
            &ctx.state,
            &format!("/api/v1/parties/{party_id}/control"),
            &stranger_tok,
            serde_json::json!({ "action": "pause" }),
        )
        .await;
        assert_eq!(res.status(), StatusCode::FORBIDDEN);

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

        let res = get(
            &ctx.state,
            &format!("/api/v1/parties/{party_id}"),
            &alice_tok,
        )
        .await;
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn control_set_subtitle_burns_a_bitmap_track_and_rejects_unburnable() {
        use mariner_core::models::subtitle;
        use mariner_core::{NewSubtitle, SubtitleSource};

        let ctx = ctx().await;
        let item = seed_party_item(&ctx).await;
        let (_alice, alice_tok) = seed_user_token(&ctx, "alice", true).await;
        let now = mariner_core::test_support::now_secs();
        subtitle::insert_or_ignore(
            &ctx.handle,
            &NewSubtitle {
                media_item_id: item.clone(),
                language: Some("eng".into()),
                title: None,
                format: "hdmv_pgs_subtitle".into(),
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
            },
        )
        .await
        .expect("pgs row");
        subtitle::insert_or_ignore(
            &ctx.handle,
            &NewSubtitle {
                media_item_id: item.clone(),
                language: Some("eng".into()),
                title: None,
                format: "srt".into(),
                source: SubtitleSource::Embedded,
                forced: false,
                is_default: false,
                hearing_impaired: false,
                track_index: Some(1),
                file_path: None,
                converted_path: None,
                provider: None,
                provider_file_id: None,
                created_at: now,
                updated_at: now,
            },
        )
        .await
        .expect("srt row");
        let rows = subtitle::find_by_media_item_id(&ctx._db.pool, item.clone())
            .await
            .expect("rows");
        let pgs_id = rows
            .iter()
            .find(|r| r.format == "hdmv_pgs_subtitle")
            .expect("pgs")
            .id
            .to_string();
        let text_id = rows
            .iter()
            .find(|r| r.format == "srt")
            .expect("srt")
            .id
            .to_string();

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
            &format!("/api/v1/parties/{party_id}/start"),
            &alice_tok,
            serde_json::json!({}),
        )
        .await;
        assert_eq!(res.status(), StatusCode::OK);

        let res = post(
            &ctx.state,
            &format!("/api/v1/parties/{party_id}/control"),
            &alice_tok,
            serde_json::json!({ "action": "set_subtitle", "track_id": pgs_id }),
        )
        .await;
        assert_eq!(res.status(), StatusCode::NO_CONTENT);
        let detail = get(
            &ctx.state,
            &format!("/api/v1/parties/{party_id}"),
            &alice_tok,
        )
        .await;
        assert_eq!(detail.status(), StatusCode::OK);
        let body = body_json(detail).await;
        assert_eq!(
            body["transport"]["session"]["subtitle_track_id"], pgs_id,
            "room transport carries the selected burn track"
        );

        let res = post(
            &ctx.state,
            &format!("/api/v1/parties/{party_id}/control"),
            &alice_tok,
            serde_json::json!({ "action": "set_subtitle", "track_id": text_id }),
        )
        .await;
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);

        let res = post(
            &ctx.state,
            &format!("/api/v1/parties/{party_id}/control"),
            &alice_tok,
            serde_json::json!({
                "action": "set_subtitle",
                "track_id": mariner_core::SubtitleId::new().to_string()
            }),
        )
        .await;
        assert_eq!(res.status(), StatusCode::NOT_FOUND);

        let res = post(
            &ctx.state,
            &format!("/api/v1/parties/{party_id}/control"),
            &alice_tok,
            serde_json::json!({ "action": "set_subtitle", "track_id": null }),
        )
        .await;
        assert_eq!(res.status(), StatusCode::NO_CONTENT);
        let detail = get(
            &ctx.state,
            &format!("/api/v1/parties/{party_id}"),
            &alice_tok,
        )
        .await;
        let body = body_json(detail).await;
        assert!(body["transport"]["session"]["subtitle_track_id"].is_null());
    }

    #[tokio::test]
    async fn sse_history_pool_failure_is_sanitized_and_reconnect_arms_the_seat_once() {
        let ctx = ctx().await;
        let item = seed_party_item(&ctx).await;
        let (alice, token) = seed_user_token(&ctx, "alice", true).await;
        let created = post(
            &ctx.state,
            "/api/v1/parties",
            &token,
            serde_json::json!({ "item_id": item }),
        )
        .await;
        let party = body_json(created).await;
        let uri = format!("/api/v1/parties/{}", party["id"].as_str().unwrap());
        let events = format!("{uri}/events");
        let started = post(
            &ctx.state,
            &format!("{uri}/start"),
            &token,
            serde_json::json!({}),
        )
        .await;
        assert!(started.status().is_success());

        // Only playback discovery fails. Auth, entitlement checks and the
        // shared registry still see the valid, seated participant.
        let pool = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
        pool.close().await;
        let mut failed = ctx.state.clone();
        failed.playback_service = PlaybackService::new(pool).with_write_actor(ctx.handle.clone());
        let response = get(&failed, &events, &token).await;
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(
            body_json(response).await,
            serde_json::json!({
                "code": "internal_server_error", "message": "internal server error"
            })
        );
        let detail = body_json(get(&ctx.state, &uri, &token).await).await;
        assert_eq!(detail["seats"][0]["user_id"], alice.to_string());
        assert_eq!(detail["seats"][0]["connected"], false);
        let history = async || {
            ctx.state
                .playback_service
                .reconcile(alice.clone(), item.clone(), true, None, None)
                .await
                .unwrap()
        };
        let before = history().await;
        assert_eq!(before.revision, 0);
        assert!(before.state.is_none());

        // A solo write during the gap must be observed by the healthy read.
        ctx.state
            .playback_service
            .update_position(alice.clone(), item.clone(), 1500.0, 7200.0, true, None)
            .await
            .unwrap();
        let recovered = get(&ctx.state, &events, &token).await;
        assert_eq!(recovered.status(), StatusCode::OK);
        assert_eq!(recovered.headers()["content-type"], "text/event-stream");
        let detail = body_json(get(&ctx.state, &uri, &token).await).await;
        assert_eq!(detail["seats"][0]["connected"], true);
        let after = history().await;
        assert_eq!(after.revision, 2);
        assert!(after.state.unwrap().position_seconds < 1500.0);
        drop(recovered);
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
        // The broadcast sender outlives the seat, so the stream re-checks
        // membership per event and ends rather than serving a departed seat.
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

        // Her own leave broadcast reaches her stream; the re-check ends it.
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
        // The party ends by presence, not encoder exit: a finished transcode
        // leaves the room alive and broadcasts no `party.ended`.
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

        let detail = get(
            &state,
            &format!("/api/v1/parties/{party_id}"),
            &mom_session.token,
        )
        .await;
        assert_eq!(detail.status(), StatusCode::OK, "room survives completion");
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
        // `party.ended` must not be swallowed by the re-check: it is broadcast
        // as the room is removed, so the registry may already be empty when
        // the receiver pulls it.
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
                            delivered_mode: "sdr".to_owned(),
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
                // Always gone, so every sweep re-mints and fails past the
                // ceiling. A busy (held) slot is deferred, not ceiling-consuming.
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

        // Each re-mint fails; past the ceiling the party ends stream_failed.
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
