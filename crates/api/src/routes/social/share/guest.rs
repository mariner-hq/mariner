//! Token-scoped guest surface — no session; the share token is the credential. Every
//! handler validates the token before resolving any entity or consuming rate-limit
//! budget, and serves exactly the token's scope.

use crate::error::ApiError;
use crate::middleware::OptionalAuthUser;
use crate::routes::dto::{
    GuestShareResponse, HlsSessionResponse, ItemResponse, LibraryResponse, PaginatedItemsResponse,
    PaginatedLibraryItemsResponse, ShowDetailResponse, SubtitleResponse, TechnicalInfoResponse,
};
use crate::routes::hls::{HlsEndQuery, HlsStartQuery, hls_file_not_found, serve_hls_session_file};
use crate::routes::images::{api_error, checked_kind, respond};
use crate::routes::pagination::{PaginationParams, clamp_pagination};
use crate::routes::stream::{MediaRequest, TranscodeQuery, serve_media};
use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, Method, StatusCode, header};
use axum::response::Response;
use mariner_core::ModelError;
use mariner_core::ShareScope;
use mariner_core::services::{
    HlsService, HlsSessionOptions, RemuxService, ShareService, StreamService, TranscodeService,
    Viewer,
};
use mariner_core::{FilterField, FilterNode, FilterOperator, FilterValue};
use mariner_core::{ItemId, LibraryId, SeasonId, ShowId, SubtitleId};
use mariner_core::{SortDirection, SortField, SortKey};
use serde::Deserialize;

/// Per-token rate limit for the guest surfaces that can spawn expensive work
/// (transcode/remux/ffprobe/ffmpeg). Call AFTER the token is validated, so a
/// garbage token never consumes a limiter key.
fn guest_rate_limit(state: &crate::AppState, token: &str) -> Result<(), ApiError> {
    state
        .guest_stream_rate_limiter
        .check(token)
        .map_err(|retry_after| {
            ApiError::TooManyRequests(format!("too many requests — retry in {retry_after}s"))
        })
}

/// Query for the guest library-items listing: pagination plus the library
/// selector a server-scoped token must provide (`library` tokens ignore it).
#[derive(Debug, Deserialize)]
pub struct GuestItemsQuery {
    /// Number of items to skip (default: 0).
    #[serde(default)]
    pub offset: Option<i64>,
    /// Maximum items to return (default: 20, max: 100).
    #[serde(default)]
    pub limit: Option<i64>,
    /// Which library to browse — required for server-scoped tokens.
    #[serde(default)]
    pub library_id: Option<String>,
    /// Optional case-insensitive title search within the library.
    #[serde(default)]
    pub q: Option<String>,
}

/// Resolve a share token and return what it grants: the shared library (with
/// item count) or the shared item. No session required.
///
/// Rejects unknown (404→401), expired (401), and revoked (401) tokens; an
/// item token presented here returns the item, never the library.
#[utoipa::path(
    get,
    path = "/api/v1/share/{token}",
    params(
        ("token" = String, Path, description = "The share token from the share link"),
    ),
    responses(
        (status = 200, description = "Token scope — library or item", body = GuestShareResponse),
        (status = 401, description = "Unknown, expired, or revoked token"),
        (status = 404, description = "The shared library/item no longer exists"),
        (status = 500, description = "Internal server error"),
    ),
    tag = "share",
    security(())
)]
pub(crate) async fn get_share_scope(
    State(state): State<crate::AppState>,
    Path(token): Path<String>,
    auth: OptionalAuthUser,
) -> Result<Json<GuestShareResponse>, ApiError> {
    let token = state.share_service.validate(&token).await?;

    match token.scope {
        ShareScope::Library => {
            let library_id = token
                .library_id
                .ok_or(ModelError::ShareTokenScopeMismatch)?;
            let lib = state.library_service.get_by_id(library_id, None).await?;
            let library = LibraryResponse::from_library(&lib.library, lib.item_count);
            Ok(Json(GuestShareResponse::for_library(
                library,
                token.expires_at,
            )))
        }
        ShareScope::Item => {
            let item_id = token.item_id.ok_or(ModelError::ShareTokenScopeMismatch)?;
            let item = state
                .item_service
                .get_item(item_id, None, None, false)
                .await?;
            Ok(Json(GuestShareResponse::for_item(
                ItemResponse::from_enriched_localized(&item, &auth.ui_language),
                token.expires_at,
            )))
        }
        ShareScope::Server => {
            let libraries = state
                .library_service
                .list_all_unrestricted()
                .await?
                .into_iter()
                .map(|lib| LibraryResponse::from_library(&lib.library, lib.item_count))
                .collect();
            Ok(Json(GuestShareResponse::for_server(
                libraries,
                token.expires_at,
            )))
        }
    }
}

/// List the items of a shared library, paginated. Library tokens browse their
/// one library (the `library_id` query is ignored); server tokens must supply
/// `?library_id=` to choose which granted library to browse. An item-scoped
/// token cannot browse a library (403). No session required.
#[utoipa::path(
    get,
    path = "/api/v1/share/{token}/items",
    params(
        ("token" = String, Path, description = "The share token from the share link"),
        ("offset" = Option<i64>, Query, description = "Number of items to skip (default: 0)"),
        ("limit" = Option<i64>, Query, description = "Maximum items to return (default: 20, max: 100)"),
        ("library_id" = Option<String>, Query, description = "Which library to browse — required for server-scoped tokens"),
        ("q" = Option<String>, Query, description = "Optional case-insensitive title search within the library"),
    ),
    responses(
        (status = 200, description = "Structured entries of the shared library", body = PaginatedLibraryItemsResponse),
        (status = 401, description = "Unknown, expired, or revoked token"),
        (status = 403, description = "Item-scoped token cannot browse a library"),
        (status = 404, description = "Shared library no longer exists"),
        (status = 422, description = "Missing library_id for a server token"),
        (status = 500, description = "Internal server error"),
    ),
    tag = "share",
    security(())
)]
pub(crate) async fn get_share_library_items(
    State(state): State<crate::AppState>,
    Path(token): Path<String>,
    Query(params): Query<GuestItemsQuery>,
    auth: OptionalAuthUser,
) -> Result<Json<PaginatedLibraryItemsResponse>, ApiError> {
    let token = state.share_service.validate(&token).await?;

    let library_id = match token.scope {
        ShareScope::Library => token
            .library_id
            .clone()
            .ok_or(ModelError::ShareTokenScopeMismatch)?,
        ShareScope::Server => {
            let raw = params.library_id.as_deref().ok_or_else(|| {
                ApiError::Model(ModelError::InvalidFieldValue {
                    field_name: "library_id".into(),
                    message: "library_id is required for server-scoped tokens".into(),
                })
            })?;
            let id = LibraryId::parse_str(raw)?;
            // Confirm the library exists so a server token can't probe ids for a 200/404 oracle.
            state.library_service.get_by_id(id.clone(), None).await?;
            id
        }
        ShareScope::Item => return Err(ApiError::Model(ModelError::ShareTokenScopeMismatch)),
    };

    let (offset, limit) = clamp_pagination(PaginationParams {
        offset: params.offset,
        limit: params.limit,
    });
    // A non-empty `q` is a case-insensitive title search through the compound engine;
    // bound the length so a caller can't hand it an arbitrarily large match pattern.
    if params
        .q
        .as_deref()
        .map(str::trim)
        .is_some_and(|q| q.len() > 120)
    {
        return Err(ApiError::UnprocessableEntity(
            "search query must be at most 120 characters".into(),
        ));
    }
    let filter = params
        .q
        .as_deref()
        .map(str::trim)
        .filter(|q| !q.is_empty())
        .map(|q| {
            FilterNode::clause(
                FilterField::Title,
                FilterOperator::Contains,
                FilterValue::Text(q.to_string()),
            )
        });
    // A guest's visible universe is exactly the chosen library.
    let viewer = Viewer::guest(library_id.clone());
    let result = state
        .browse_service
        .list_library_entries_filtered(
            library_id,
            filter,
            offset,
            limit,
            vec![SortKey {
                field: SortField::Title,
                direction: SortDirection::Asc,
            }],
            &viewer,
        )
        .await?;

    Ok(Json(PaginatedLibraryItemsResponse::from_result_localized(
        result,
        &auth.ui_language,
    )))
}

/// Get a single item's detail through a share token. The item must fall
/// inside the token's scope — a library token covers items in its library,
/// an item token covers exactly its own item (403 otherwise). No session
/// required.
#[utoipa::path(
    get,
    path = "/api/v1/share/{token}/items/{id}",
    params(
        ("token" = String, Path, description = "The share token from the share link"),
        ("id" = String, Path, description = "Media item id"),
    ),
    responses(
        (status = 200, description = "Item detail with effective metadata", body = ItemResponse),
        (status = 401, description = "Unknown, expired, or revoked token"),
        (status = 403, description = "Item outside the token's scope"),
        (status = 404, description = "Item not found"),
        (status = 500, description = "Internal server error"),
    ),
    tag = "share",
    security(())
)]
pub(crate) async fn get_share_item(
    State(state): State<crate::AppState>,
    Path((token, id)): Path<(String, String)>,
    auth: OptionalAuthUser,
) -> Result<Json<ItemResponse>, ApiError> {
    let item_id = ItemId::parse_str(&id)?;
    state
        .share_service
        .validate_scope_for_item(&token, item_id.clone())
        .await?;

    let item = state
        .item_service
        .get_item(item_id, None, None, false)
        .await?;
    Ok(Json(ItemResponse::from_enriched_localized(
        &item,
        &auth.ui_language,
    )))
}

/// Stream a media file through a share token — direct play with full HTTP
/// Range support, plus the optional transcode profile from query parameters.
/// The item must fall inside the token's scope.
///
/// Guests get the same file-serving path as authenticated users (the shared
/// `serve_media` helper) but **no playback session and no `StreamStarted`
/// event** — guest access never creates per-user playback state (a design
/// decision).
#[utoipa::path(
    get,
    path = "/api/v1/share/{token}/items/{id}/stream",
    params(
        ("token" = String, Path, description = "The share token from the share link"),
        ("id" = String, Path, description = "Media item id"),
        ("container" = Option<String>, Query, description = "Target container, e.g. mp4 (transcode)"),
        ("video_codec" = Option<String>, Query, description = "Target video codec, e.g. h264 (transcode)"),
        ("audio_codec" = Option<String>, Query, description = "Target audio codec, e.g. aac (transcode)"),
        ("start_seconds" = Option<f64>, Query, description = "Where to anchor the served stream (remux/resume); omitted or 0 = from the start"),
    ),
    responses(
        (status = 200, description = "Media bytes (direct play or transcode)"),
        (status = 401, description = "Unknown, expired, or revoked token"),
        (status = 403, description = "Item outside the token's scope"),
        (status = 404, description = "Item not found"),
        (status = 500, description = "Internal server error"),
    ),
    tag = "share",
    security(())
)]
// Axum extractor parameters — a params struct would need manual
// `FromRequestParts` plumbing for no caller benefit (acknowledges the
// ergonomics wart and accepts it here; same as `stream_item`).
#[allow(clippy::too_many_arguments)]
pub(crate) async fn guest_stream(
    State(state): State<crate::AppState>,
    State(stream): State<StreamService>,
    State(transcode): State<TranscodeService>,
    State(remux): State<RemuxService>,
    State(share): State<ShareService>,
    Path((token, id)): Path<(String, String)>,
    method: Method,
    headers: HeaderMap,
    Query(query): Query<TranscodeQuery>,
) -> Result<Response, ApiError> {
    let item_id = ItemId::parse_str(&id)?;
    let range_value = headers.get(header::RANGE).and_then(|v| v.to_str().ok());

    // Validate the token BEFORE consuming rate-limit budget: an invalid token must
    // 401, and garbage must never burn a limiter key (the `MAX_KEYS` fail-closed path).
    share
        .validate_scope_for_item(&token, item_id.clone())
        .await?;

    // A share link is bearer access, so per-token rate limiting caps how fast one
    // link can drive the transcode/remux machinery.
    match state.guest_stream_rate_limiter.check(&token) {
        Ok(()) => {}
        Err(retry_after) => {
            return Err(ApiError::TooManyRequests(format!(
                "too many requests — retry in {retry_after}s"
            )));
        }
    }

    // Guests carry no per-user restriction — the token's scope IS the access control,
    // so the grant check is skipped (viewer = None). `may_build = false`: guests
    // consume the remux cache but never spawn remux jobs.
    let meta = stream.resolve_metadata(item_id.clone(), None, None).await?;

    serve_media(
        &transcode,
        &remux,
        MediaRequest {
            item_id: &item_id,
            meta,
            range_value,
            method,
            delivery: query.delivery(true)?,
        },
    )
    .await
}

/// Cached technical info through a share token. Guests never trigger a probe, so
/// an unprobed/failed item returns no summary and the guest player falls back to
/// HLS; the raw probe error stays hidden.
#[utoipa::path(
    get,
    path = "/api/v1/share/{token}/items/{id}/technical-info",
    params(
        ("token" = String, Path, description = "The share token from the share link"),
        ("id" = String, Path, description = "Media item id"),
    ),
    responses(
        (status = 200, description = "Probed technical data (summary absent when unprobed/failed)", body = TechnicalInfoResponse),
        (status = 401, description = "Unknown, expired, or revoked token"),
        (status = 403, description = "Item outside the token's scope"),
        (status = 404, description = "Item not found"),
        (status = 500, description = "Internal server error"),
    ),
    tag = "share",
    security(())
)]
pub(crate) async fn get_guest_technical_info(
    State(state): State<crate::AppState>,
    Path((token, id)): Path<(String, String)>,
) -> Result<Json<TechnicalInfoResponse>, ApiError> {
    let item_id = ItemId::parse_str(&id)?;
    state
        .share_service
        .validate_scope_for_item(&token, item_id.clone())
        .await?;

    let detail = state
        .technical_info_service
        .get_technical_info(item_id, None, None, false)
        .await?;
    // Guest HDR toggling is deferred; guest sessions stay SDR.
    Ok(Json(TechnicalInfoResponse::from_detail(&detail, false)))
}

/// Start a guest HLS transcoding session through a share token. Mirrors the
/// authenticated start route but the token is the credential: the item must be
/// in scope, no playback row or `StreamStarted` event is created, and the
/// session is bound to the token. No session required.
#[utoipa::path(
    get,
    path = "/api/v1/share/{token}/items/{id}/hls",
    params(
        ("token" = String, Path, description = "The share token from the share link"),
        ("id" = String, Path, description = "Media item id"),
        ("start_seconds" = Option<f64>, Query, description = "Where in the source the transcode begins, in seconds (resume/far-seek). Omitted or 0 = from the start."),
        ("client_session_id" = Option<String>, Query, description = "The client's per-tab/device identity: a new session from the same client replaces its previous session; other clients' sessions are left running."),
        ("subtitle_track_id" = Option<String>, Query, description = "Embedded bitmap subtitle track id (PGS/DVD) to burn into the transcoded video. Omitted = none; text tracks use the WebVTT endpoint instead.")
    ),
    responses(
        (status = 200, description = "Guest HLS session created", body = HlsSessionResponse),
        (status = 401, description = "Unknown, expired, or revoked token"),
        (status = 403, description = "Item outside the token's scope"),
        (status = 404, description = "Item not found or file missing"),
        (status = 422, description = "Source too low-res for any tier"),
        (status = 429, description = "Per-token rate limit exceeded"),
        (status = 500, description = "Internal server error"),
    ),
    tag = "share",
    security(())
)]
pub(crate) async fn guest_hls_session(
    State(state): State<crate::AppState>,
    State(hls): State<HlsService>,
    State(stream): State<StreamService>,
    Path((token, id)): Path<(String, String)>,
    Query(query): Query<HlsStartQuery>,
) -> Result<Response, ApiError> {
    let item_id = ItemId::parse_str(&id)?;

    // Validate the token before consuming limiter budget (see guest_stream).
    state
        .share_service
        .validate_scope_for_item(&token, item_id.clone())
        .await?;

    // Same per-token bound as guest direct streaming: a share link is bearer access,
    // so cap how fast one link drives the transcode machinery.
    match state.guest_stream_rate_limiter.check(&token) {
        Ok(()) => {}
        Err(retry_after) => {
            return Err(ApiError::TooManyRequests(format!(
                "too many requests — retry in {retry_after}s"
            )));
        }
    }

    // A negative or non-finite start position is a client error — never let
    // it reach ffmpeg's `-ss` (the service clamps the valid range further).
    let start_seconds = match query.start_seconds {
        Some(s) if s.is_finite() && s >= 0.0 => s,
        Some(_) => {
            return Err(ApiError::UnprocessableEntity(
                "start_seconds must be a non-negative number".into(),
            ));
        }
        None => 0.0,
    };

    if query
        .client_session_id
        .as_ref()
        .is_some_and(|id| id.len() > 128)
    {
        return Err(ApiError::UnprocessableEntity(
            "client_session_id must be at most 128 characters".into(),
        ));
    }

    let subtitle_track_id = query
        .subtitle_track_id
        .as_deref()
        .map(mariner_core::SubtitleId::parse_str)
        .transpose()?;

    let started = hls
        .start_guest_session(
            &stream,
            item_id,
            token.clone(),
            HlsSessionOptions {
                audio_index: None,
                start_seconds,
                client_id: query.client_session_id,
                party_id: None,
                per_user_permit_key: None,
                subtitle_track_id,
                // Guest HDR toggling is deferred; guest shares stay SDR.
                hdr: false,
            },
        )
        .await?;

    let body = HlsSessionResponse::from_info(
        &started.info,
        started.duration_seconds,
        started.start_seconds,
        &format!("/api/v1/share/{token}"),
    );
    let json = match serde_json::to_vec(&body) {
        Ok(json) => json,
        Err(e) => {
            // Same slot-hygiene as the authenticated route: a serialization
            // failure must not hold the transcode slot for the idle timeout.
            let _ = hls
                .end_guest_session(&started.info.session_id, &token)
                .await;
            return Err(ApiError::Internal(format!(
                "failed to serialize response: {e}"
            )));
        }
    };
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "application/json")
        .body(axum::body::Body::from(json))
        .map_err(|e| ApiError::Internal(format!("failed to build response: {e}")))
}

/// End a guest HLS session. The token must still be valid and must own the
/// session. No session required.
#[utoipa::path(
    delete,
    path = "/api/v1/share/{token}/hls/{session_id}",
    params(
        ("token" = String, Path, description = "The share token from the share link"),
        ("session_id" = String, Path, description = "HLS session id"),
        ("client_session_id" = Option<String>, Query, description = "The guest tab's client identity as sent on start; detaches this tab's reader from a shared session. Omit to detach all of the token's readers."),
    ),
    responses(
        (status = 204, description = "Session ended"),
        (status = 401, description = "Unknown, expired, or revoked token"),
        (status = 404, description = "Session not found or not owned by the token"),
        (status = 500, description = "Internal server error"),
    ),
    tag = "share",
    security(())
)]
pub(crate) async fn guest_end_hls_session(
    State(state): State<crate::AppState>,
    Path((token, session_id)): Path<(String, String)>,
    Query(query): Query<HlsEndQuery>,
) -> Result<StatusCode, ApiError> {
    state.share_service.validate(&token).await?;
    if query
        .client_session_id
        .as_ref()
        .is_some_and(|id| id.len() > 128)
    {
        return Err(ApiError::UnprocessableEntity(
            "client_session_id must be at most 128 characters".into(),
        ));
    }
    state
        .hls_service
        .end_guest_session_with_client(&session_id, &token, query.client_session_id.as_deref())
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Serve an HLS playlist or segment through a share token. The token must be
/// valid and must own the session. No session required.
#[utoipa::path(
    get,
    path = "/api/v1/share/{token}/hls/{session_id}/{path}",
    params(
        ("token" = String, Path, description = "The share token from the share link"),
        ("session_id" = String, Path, description = "HLS session id"),
        ("path" = String, Path, description = "Path to playlist or segment within the session dir"),
    ),
    responses(
        (status = 200, description = "HLS file served (M3U8 or TS)"),
        (status = 401, description = "Unknown, expired, or revoked token"),
        (status = 404, description = "File not found (session may have expired)"),
        (status = 500, description = "Internal server error"),
    ),
    tag = "share",
    security(())
)]
pub(crate) async fn guest_serve_hls_file(
    State(state): State<crate::AppState>,
    Path((token, session_id, file_path)): Path<(String, String, String)>,
) -> Result<Response, ApiError> {
    // Token validity (unknown/expired/revoked) is re-checked on every request,
    // so revoking a link cuts playback off on the next segment.
    state.share_service.validate(&token).await?;
    if !state
        .hls_service
        .guest_session_owner(&session_id, &token)
        .await
    {
        return Err(hls_file_not_found());
    }
    let requester_key = mariner_core::services::guest_reader_key(&token);
    serve_hls_session_file(&state.hls_service, &session_id, &file_path, &requester_key).await
}

/// Get a show with its seasons through a share token. The show must belong to
/// a library the token grants. No session required.
#[utoipa::path(
    get,
    path = "/api/v1/share/{token}/shows/{id}",
    params(
        ("token" = String, Path, description = "The share token from the share link"),
        ("id" = String, Path, description = "Show id"),
    ),
    responses(
        (status = 200, description = "Show details with seasons", body = ShowDetailResponse),
        (status = 401, description = "Unknown, expired, or revoked token"),
        (status = 403, description = "Show outside the token's scope"),
        (status = 404, description = "Show not found"),
        (status = 500, description = "Internal server error"),
    ),
    tag = "share",
    security(())
)]
pub(crate) async fn get_guest_show(
    State(state): State<crate::AppState>,
    Path((token, id)): Path<(String, String)>,
    auth: OptionalAuthUser,
) -> Result<Json<ShowDetailResponse>, ApiError> {
    // Validate the token BEFORE resolving the show (401 ahead of any 404).
    let validated = state.share_service.validate(&token).await?;
    let show_id = ShowId::parse_str(&id)?;
    let detail = state.show_service.get_show(show_id, None).await?;
    ShareService::ensure_library_in_scope(&validated, &detail.show.library_id)?;
    Ok(Json(ShowDetailResponse::from_detail_localized(
        &detail,
        &auth.ui_language,
    )))
}

/// List a season's episodes through a share token. The season's show must
/// belong to a library the token grants. No session required.
#[utoipa::path(
    get,
    path = "/api/v1/share/{token}/seasons/{id}/items",
    params(
        ("token" = String, Path, description = "The share token from the share link"),
        ("id" = String, Path, description = "Season id"),
        ("offset" = Option<i64>, Query, description = "Number of items to skip (default: 0)"),
        ("limit" = Option<i64>, Query, description = "Maximum items to return (default: 20, max: 100)"),
    ),
    responses(
        (status = 200, description = "Paginated episodes with effective metadata", body = PaginatedItemsResponse),
        (status = 401, description = "Unknown, expired, or revoked token"),
        (status = 403, description = "Season outside the token's scope"),
        (status = 404, description = "Season not found"),
        (status = 500, description = "Internal server error"),
    ),
    tag = "share",
    security(())
)]
pub(crate) async fn get_guest_season_items(
    State(state): State<crate::AppState>,
    Path((token, id)): Path<(String, String)>,
    Query(params): Query<PaginationParams>,
    auth: OptionalAuthUser,
) -> Result<Json<PaginatedItemsResponse>, ApiError> {
    // Validate the token BEFORE resolving the season (401 ahead of any 404).
    let validated = state.share_service.validate(&token).await?;
    let season_id = SeasonId::parse_str(&id)?;
    let library_id = state
        .show_service
        .library_id_for_season(season_id.clone())
        .await?;
    ShareService::ensure_library_in_scope(&validated, &library_id)?;

    let (offset, limit) = clamp_pagination(params);
    let result = state
        .show_service
        .list_season_items(season_id, offset, limit, None, None, false)
        .await?;
    Ok(Json(PaginatedItemsResponse::from_result_localized(
        result,
        &auth.ui_language,
    )))
}

/// Serve an item's cached artwork through a share token. The item must be in
/// scope. No session required.
#[utoipa::path(
    get,
    path = "/api/v1/share/{token}/items/{id}/images/{kind}",
    params(
        ("token" = String, Path, description = "The share token from the share link"),
        ("id" = String, Path, description = "Media item id"),
        ("kind" = String, Path, description = "Artwork kind (poster | backdrop | still)"),
    ),
    responses(
        (status = 200, description = "Artwork bytes (or 302 to the origin)"),
        (status = 401, description = "Unknown, expired, or revoked token"),
        (status = 403, description = "Item outside the token's scope"),
        (status = 404, description = "No artwork"),
        (status = 500, description = "Internal server error"),
    ),
    tag = "share",
    security(())
)]
pub(crate) async fn get_guest_item_image(
    State(state): State<crate::AppState>,
    Path((token, id, kind)): Path<(String, String, String)>,
) -> Result<Response, ApiError> {
    checked_kind(&kind)?;
    let item_id = ItemId::parse_str(&id)?;
    state
        .share_service
        .validate_scope_for_item(&token, item_id.clone())
        .await?;
    let service = state
        .image_service
        .as_ref()
        .ok_or_else(|| ApiError::ServiceUnavailable("image cache not configured".into()))?;
    match service.resolve_item(&item_id, &kind).await {
        Ok(resolution) => respond(resolution, &id, &kind).await,
        Err(e) => Err(api_error(e, &id, &kind)),
    }
}

/// Serve a show's cached artwork through a share token. No session required.
#[utoipa::path(
    get,
    path = "/api/v1/share/{token}/shows/{id}/images/{kind}",
    params(
        ("token" = String, Path, description = "The share token from the share link"),
        ("id" = String, Path, description = "Show id"),
        ("kind" = String, Path, description = "Artwork kind (poster | backdrop | still)"),
    ),
    responses(
        (status = 200, description = "Artwork bytes (or 302 to the origin)"),
        (status = 401, description = "Unknown, expired, or revoked token"),
        (status = 403, description = "Show outside the token's scope"),
        (status = 404, description = "No artwork"),
        (status = 500, description = "Internal server error"),
    ),
    tag = "share",
    security(())
)]
pub(crate) async fn get_guest_show_image(
    State(state): State<crate::AppState>,
    Path((token, id, kind)): Path<(String, String, String)>,
) -> Result<Response, ApiError> {
    let validated = state.share_service.validate(&token).await?;
    checked_kind(&kind)?;
    let show_id = ShowId::parse_str(&id)?;
    let library_id = state
        .show_service
        .library_id_for_show(show_id.clone())
        .await?;
    ShareService::ensure_library_in_scope(&validated, &library_id)?;
    let service = state
        .image_service
        .as_ref()
        .ok_or_else(|| ApiError::ServiceUnavailable("image cache not configured".into()))?;
    match service.resolve_show(&show_id, &kind).await {
        Ok(resolution) => respond(resolution, &id, &kind).await,
        Err(e) => Err(api_error(e, &id, &kind)),
    }
}

/// Serve a season's cached artwork through a share token. No session required.
#[utoipa::path(
    get,
    path = "/api/v1/share/{token}/seasons/{id}/images/{kind}",
    params(
        ("token" = String, Path, description = "The share token from the share link"),
        ("id" = String, Path, description = "Season id"),
        ("kind" = String, Path, description = "Artwork kind (poster | backdrop | still)"),
    ),
    responses(
        (status = 200, description = "Artwork bytes (or 302 to the origin)"),
        (status = 401, description = "Unknown, expired, or revoked token"),
        (status = 403, description = "Season outside the token's scope"),
        (status = 404, description = "No artwork"),
        (status = 500, description = "Internal server error"),
    ),
    tag = "share",
    security(())
)]
pub(crate) async fn get_guest_season_image(
    State(state): State<crate::AppState>,
    Path((token, id, kind)): Path<(String, String, String)>,
) -> Result<Response, ApiError> {
    let validated = state.share_service.validate(&token).await?;
    checked_kind(&kind)?;
    let season_id = SeasonId::parse_str(&id)?;
    let library_id = state
        .show_service
        .library_id_for_season(season_id.clone())
        .await?;
    ShareService::ensure_library_in_scope(&validated, &library_id)?;
    let service = state
        .image_service
        .as_ref()
        .ok_or_else(|| ApiError::ServiceUnavailable("image cache not configured".into()))?;
    match service.resolve_season(&season_id, &kind).await {
        Ok(resolution) => respond(resolution, &id, &kind).await,
        Err(e) => Err(api_error(e, &id, &kind)),
    }
}

/// List an item's subtitle tracks through a share token. The item must be in
/// scope. No session required.
#[utoipa::path(
    get,
    path = "/api/v1/share/{token}/items/{id}/subtitles",
    params(
        ("token" = String, Path, description = "The share token from the share link"),
        ("id" = String, Path, description = "Media item id"),
    ),
    responses(
        (status = 200, description = "Discoverable subtitle tracks", body = [SubtitleResponse]),
        (status = 401, description = "Unknown, expired, or revoked token"),
        (status = 403, description = "Item outside the token's scope"),
        (status = 404, description = "Item not found"),
        (status = 500, description = "Internal server error"),
    ),
    tag = "share",
    security(())
)]
pub(crate) async fn get_guest_subtitles(
    State(state): State<crate::AppState>,
    Path((token, id)): Path<(String, String)>,
) -> Result<Json<Vec<SubtitleResponse>>, ApiError> {
    let item_id = ItemId::parse_str(&id)?;
    state
        .share_service
        .validate_scope_for_item(&token, item_id.clone())
        .await?;
    // Subtitle discovery triggers an ffprobe + sidecar scan on a cache miss;
    // bound it per token like the other expensive guest surfaces.
    guest_rate_limit(&state, &token)?;
    // No viewer: the token's scope is the authorization (guests get no
    // parental restriction).
    let tracks = state.subtitle_service.list(item_id, None, None).await?;
    Ok(Json(
        tracks.iter().map(SubtitleResponse::from_subtitle).collect(),
    ))
}

/// Serve an item's subtitle track as WebVTT through a share token. The item
/// must be in scope. No session required.
#[utoipa::path(
    get,
    path = "/api/v1/share/{token}/items/{id}/subtitles/{track_id}",
    params(
        ("token" = String, Path, description = "The share token from the share link"),
        ("id" = String, Path, description = "Media item id"),
        ("track_id" = String, Path, description = "Subtitle track id from the listing"),
    ),
    responses(
        (status = 200, description = "WebVTT subtitle file", content_type = "text/vtt"),
        (status = 401, description = "Unknown, expired, or revoked token"),
        (status = 403, description = "Item outside the token's scope"),
        (status = 404, description = "Item or track not found"),
        (status = 422, description = "Track format is not convertible to WebVTT"),
        (status = 500, description = "Internal server error"),
    ),
    tag = "share",
    security(())
)]
pub(crate) async fn get_guest_subtitle_track(
    State(state): State<crate::AppState>,
    Path((token, id, track_id)): Path<(String, String, String)>,
) -> Result<Response, ApiError> {
    let item_id = ItemId::parse_str(&id)?;
    state
        .share_service
        .validate_scope_for_item(&token, item_id.clone())
        .await?;
    // Serving a track can materialize it via ffmpeg on a cache miss.
    guest_rate_limit(&state, &token)?;
    let served = state
        .subtitle_service
        .serve(item_id, SubtitleId::parse_str(&track_id)?, None, None)
        .await?;

    let bytes = tokio::fs::read(&served.path)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to read subtitle file: {e}")))?;

    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "text/vtt; charset=utf-8")
        .header(header::CACHE_CONTROL, "private, max-age=86400")
        .body(axum::body::Body::from(bytes))
        .map_err(|e| ApiError::Internal(format!("failed to build subtitle response: {e}")))
}
