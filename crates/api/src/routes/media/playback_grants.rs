//! Bearer-only management and a credentialless native media transport.
use super::stream::{TranscodeQuery, serve_media};
use crate::{
    AppState,
    error::{ApiError, ErrorBody},
    middleware::{AuthUser, auth::extract_bearer_token},
    routes::dto::{AttachmentBytes, PlaybackGrantResponse, PlaybackRenewalResponse},
};
use axum::{
    Json, Router,
    body::Body,
    extract::{
        MatchedPath, Path, Query, Request, State,
        rejection::{JsonRejection, QueryRejection},
    },
    http::{HeaderMap, HeaderValue, Method, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
    routing::{delete, get, post},
};
use futures::{StreamExt, stream};
use mariner_core::{
    ItemId, ModelError, PlaybackGrantId,
    events::StreamStarted,
    services::{
        TranscodeProfile,
        playback_grants::{Delivery, GrantError, Reader},
    },
};
use serde::Deserialize;
use std::time::Duration;
use tokio::time::Instant;
use tower::{Layer, ServiceExt};
use tower_http::{
    cors::{Any, CorsLayer},
    set_header::SetResponseHeaderLayer,
};
use utoipa::ToSchema;

const MEDIA: &str = "/api/v1/items/:id/playback-stream";

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/items/:id/playback-grants", post(issue))
        .route("/api/v1/playback-grants/:grant_id/renew", post(renew))
        .route("/api/v1/playback-grants/:grant_id", delete(revoke))
        .route_layer(axum::middleware::from_fn(require_bearer))
        .route(MEDIA, get(play).head(probe))
        .layer(SetResponseHeaderLayer::overriding(
            header::CACHE_CONTROL,
            HeaderValue::from_static("private, no-store"),
        ))
}

// The outer CORS layer handles OPTIONS before any route-local layers run.
pub(crate) async fn cors(request: Request, next: Next) -> Response {
    let mut layer = CorsLayer::new();
    if request
        .extensions()
        .get::<MatchedPath>()
        .is_some_and(|path| path.as_str() == MEDIA)
    {
        layer = layer
            .allow_origin(Any)
            .allow_methods([Method::GET, Method::HEAD])
            .allow_headers([header::RANGE])
            .expose_headers([
                header::ACCEPT_RANGES,
                header::CONTENT_RANGE,
                header::CONTENT_LENGTH,
            ]);
    }
    match layer.layer(next).oneshot(request).await {
        Ok(response) => response,
        Err(never) => match never {},
    }
}

async fn require_bearer(request: Request, next: Next) -> Response {
    if extract_bearer_token(request.headers()).is_none() {
        return ApiError::Model(ModelError::InvalidCredentials).into_response();
    }
    next.run(request).await
}

impl From<GrantError> for ApiError {
    fn from(error: GrantError) -> Self {
        match error {
            GrantError::Unauthorized => Self::Model(ModelError::InvalidCredentials),
            GrantError::Unsupported => Self::UnprocessableEntity(error.to_string()),
            GrantError::Busy => Self::ServiceUnavailable(error.to_string()),
            GrantError::Stream(e) => e.into(),
            GrantError::Lookup(e) => e.into(),
        }
    }
}

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum PlaybackGrantMode {
    Direct,
    Remux,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PlaybackGrantRequest {
    mode: PlaybackGrantMode,
    /// A native container token for direct play, or mp4 for remux.
    container: String,
    video_codec: String,
    audio_codec: Option<String>,
    /// Absolute audio stream index for remux delivery.
    audio_index: Option<i64>,
    /// Remux anchor. Direct players seek with Range.
    start_seconds: Option<f64>,
}

fn anchor(mode: Delivery, start: Option<f64>) -> Result<f64, ApiError> {
    let seconds = start.unwrap_or_default();
    if !seconds.is_finite() || seconds < 0.0 || (mode == Delivery::Direct && seconds != 0.0) {
        return Err(ApiError::BadRequest("invalid playback anchor".into()));
    }
    Ok(seconds)
}

/// Mint a reusable URL with a signed-in viewer's bearer. Send the native
/// player's negotiated profile. Transport is always playback_sync read-only:
/// keep one authenticated progress writer across retries and HLS fallback.
/// Renew even while paused. After expiry or restart mint again and resume.
#[utoipa::path(post, path="/api/v1/items/{id}/playback-grants", tag="streaming",
    security(("bearerAuth"=[])), params(("id"=String, Path, description="Item ID")),
    operation_id="issue_playback_grant", request_body=PlaybackGrantRequest, responses(
        (status=200,description="Playback URL and relative timing in seconds",body=PlaybackGrantResponse),
        (status=400,description="Invalid anchor or request",body=ErrorBody),
        (status=401,description="Session bearer required",body=ErrorBody),
        (status=404,description="Item missing or inaccessible",body=ErrorBody),
        (status=422,description="Invalid item ID or incompatible profile; use authenticated HLS for unsupported delivery",body=ErrorBody),
        (status=503,description="Grant capacity reached",body=ErrorBody)))]
pub async fn issue(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<String>,
    input: Result<Json<PlaybackGrantRequest>, JsonRejection>,
) -> Result<Json<PlaybackGrantResponse>, ApiError> {
    let Json(input) =
        input.map_err(|_| ApiError::BadRequest("invalid playback grant request".into()))?;
    let item = ItemId::parse_str(&id)?;
    let mode = match input.mode {
        PlaybackGrantMode::Direct => Delivery::Direct,
        PlaybackGrantMode::Remux => Delivery::Remux,
    };
    let start = anchor(mode, input.start_seconds)?;
    let profile = TranscodeProfile {
        audio_index: input.audio_index,
        container: input.container,
        video_codec: Some(input.video_codec),
        audio_codec: input.audio_codec,
    };
    let interval = state.config_store.playback_grant_renewal_seconds();
    let issued = state
        .playback_grants
        .issue(
            auth.session_id,
            &auth.session_token,
            item.clone(),
            mode,
            profile,
            interval,
        )
        .await?;
    Ok(Json(PlaybackGrantResponse::new(
        &item, issued, interval, start,
    )))
}

/// Renew with the original bearer session. The media URL stays valid without
/// reattaching it. Media traffic never renews the grant. Retry window: 60s.
#[utoipa::path(post, path="/api/v1/playback-grants/{grant_id}/renew", tag="streaming",
    operation_id="renew_playback_grant",
    security(("bearerAuth"=[])), params(("grant_id"=String, Path, description="Management ID")),
    responses((status=200,description="New timing from now",body=PlaybackRenewalResponse),
    (status=401,description="Invalid session or inactive grant",body=ErrorBody),
    (status=404,description="Item missing or inaccessible",body=ErrorBody),
    (status=422,description="Invalid grant ID or native delivery unavailable",body=ErrorBody)))]
pub async fn renew(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<Json<PlaybackRenewalResponse>, ApiError> {
    let id = PlaybackGrantId::parse_str(&id)?;
    let interval = state.config_store.playback_grant_renewal_seconds();
    let expires = state
        .playback_grants
        .renew(&id, &auth.session_id, interval)
        .await?;
    Ok(Json(PlaybackRenewalResponse::new(interval, expires)))
}

/// Stop the originating session's grant and active responses. Idempotent.
#[utoipa::path(delete, path="/api/v1/playback-grants/{grant_id}", tag="streaming",
    operation_id="revoke_playback_grant",
    security(("bearerAuth"=[])), params(("grant_id"=String, Path, description="Management ID")),
    responses((status=204,description="No matching active grant remains for this session"),
    (status=401,description="Session bearer required",body=ErrorBody),
    (status=422,description="Invalid grant ID",body=ErrorBody)))]
pub async fn revoke(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    let id = PlaybackGrantId::parse_str(&id)?;
    state.playback_grants.revoke(&id, &auth.session_id).await;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MediaQuery {
    grant: Option<String>,
    start_seconds: Option<f64>,
}

/// Reuse the issued URL for native video, reconnects and Range seeks. Change
/// only start_seconds for a distant remux seek (media time zero is the anchor).
/// Growing remux is sequential. On delivery failure use authenticated HLS;
/// never treat authorization denial as a delivery failure.
#[utoipa::path(get, path="/api/v1/items/{id}/playback-stream", tag="streaming",
    operation_id="play_granted_stream",
    security(("playbackGrant"=[])), params(("id"=String, Path, description="Item ID"),
    ("start_seconds"=Option<f64>, Query, description="Remux anchor in seconds"),
    ("Range"=Option<String>, Header, description="Single byte range")),
    responses((status=200,description="Full media or growing remux",body=inline(AttachmentBytes),content_type="*/*",headers(("Accept-Ranges"=String))),
    (status=206,description="Partial media",body=inline(AttachmentBytes),content_type="*/*",headers(("Content-Range"=String))),
    (status=400,description="Invalid media query",body=ErrorBody),(status=401,description="Invalid grant or parent session",body=ErrorBody),
    (status=404,description="Item missing or inaccessible",body=ErrorBody),
    (status=416,description="Unsatisfiable range",headers(("Content-Range"=String))),
    (status=422,description="Invalid item ID or native delivery unavailable",body=ErrorBody),
    (status=503,description="Streaming busy",body=ErrorBody)))]
pub async fn play(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    query: Result<Query<MediaQuery>, QueryRejection>,
) -> Result<Response, ApiError> {
    media(state, id, headers, query, Method::GET).await
}

/// Probe for Accept-Ranges: bytes without starting a remux or writing progress.
#[utoipa::path(head, path="/api/v1/items/{id}/playback-stream", tag="streaming",
    operation_id="probe_granted_stream",
    security(("playbackGrant"=[])), params(("id"=String, Path, description="Item ID"),
    ("start_seconds"=Option<f64>, Query, description="Remux anchor in seconds"),
    ("Range"=Option<String>, Header, description="Single byte range")),
    responses((status=200,description="Media metadata",headers(("Accept-Ranges"=String))),(status=206,description="Partial media metadata",headers(("Content-Range"=String))),
    (status=400,description="Invalid media query"),(status=401,description="Invalid grant or parent session"),
    (status=404,description="Item missing or inaccessible"),
    (status=416,description="Unsatisfiable range"),(status=422,description="Invalid item ID or native delivery unavailable")))]
pub async fn probe(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    query: Result<Query<MediaQuery>, QueryRejection>,
) -> Result<Response, ApiError> {
    media(state, id, headers, query, Method::HEAD).await
}

async fn media(
    state: AppState,
    id: String,
    headers: HeaderMap,
    query: Result<Query<MediaQuery>, QueryRejection>,
    method: Method,
) -> Result<Response, ApiError> {
    let Query(query) = query.map_err(|_| ApiError::BadRequest("invalid playback query".into()))?;
    let item = ItemId::parse_str(&id)?;
    let reader = state
        .playback_grants
        .open(
            query.grant.as_deref().ok_or(GrantError::Unauthorized)?,
            &item,
        )
        .await?;
    let start = anchor(reader.mode(), query.start_seconds)?;
    let first_check = Instant::now() + RECHECK_INTERVAL;
    let (user_id, meta) = reader.authorize().await?;
    let range = headers.get(header::RANGE).and_then(|v| v.to_str().ok());
    let request = TranscodeQuery::native(reader.profile(), start);
    let probe = method == Method::HEAD;
    let response = tokio::select! {
        biased;
        () = reader.closed() => return Err(GrantError::Unauthorized.into()),
        result = serve_media(&state.transcode_service, &state.remux_service, item.clone(), meta, range, request, method, true) => result?,
    };
    if probe || !response.status().is_success() {
        return Ok(response);
    }
    let _ = state
        .events
        .publish(&StreamStarted {
            user_id,
            item_id: item,
            position_seconds: start,
        })
        .await;
    Ok(response.map(|body| guarded(body, reader, first_check)))
}

const RECHECK_INTERVAL: Duration = Duration::from_secs(15);

fn guarded(body: Body, reader: Reader, first_check: Instant) -> Body {
    let closed = Box::pin(reader.closed());
    let mut checks = tokio::time::interval_at(first_check, RECHECK_INTERVAL);
    checks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let state = (body.into_data_stream(), reader, closed, checks);
    Body::from_stream(stream::try_unfold(
        state,
        move |(mut data, reader, mut closed, mut checks)| async move {
            let chunk = tokio::select! {
                biased;
                () = &mut closed => return Err(axum::Error::new(GrantError::Unauthorized)),
                result = async {
                    loop {
                        tokio::select! {
                            biased;
                            _ = checks.tick() => {
                                reader.authorize().await.map_err(axum::Error::new)?;
                            }
                            result = data.next() => break result.transpose(),
                        }
                    }
                } => result?,
            };
            Ok(chunk.map(|bytes| (bytes, (data, reader, closed, checks))))
        },
    ))
}
