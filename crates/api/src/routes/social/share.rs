//! Guest sharing endpoints.
//!
//! Two surfaces live under one module:
//!
//! **Admin token management** (`/api/v1/share-tokens`) — admin-only CRUD for
//! signed, time-limited share tokens scoped to exactly one library or one
//! media item. Revocation is independent of expiry: `DELETE` kills a link
//! immediately, before its natural `expires_at`.
//!
//! **Guest access** (`/api/v1/share/{token}/...`) — unauthenticated read-only
//! endpoints that validate the token on every request and serve exactly the
//! token's scope: a library token lists and streams that library's items; an
//! item token reads and streams exactly one item and can never browse the
//! containing library. Guests get no account, no playback state, and no
//! per-user features (design decision).

use crate::error::ApiError;
use crate::middleware::{require_admin, AuthUser};
use crate::routes::dto::{
    GuestShareResponse, HlsSessionResponse, ItemResponse, LibraryResponse, PaginatedItemsResponse,
    PaginatedLibraryItemsResponse, ShareTokenResponse, ShowDetailResponse, SubtitleResponse,
    TechnicalInfoResponse,
};
use crate::routes::hls::{hls_file_not_found, serve_hls_session_file, HlsStartQuery};
use crate::routes::images::{api_error, checked_kind, respond};
use crate::routes::pagination::{clamp_pagination, PaginationParams};
use crate::routes::stream::{serve_media, TranscodeQuery};
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, Method, StatusCode};
use axum::response::Response;
use axum::routing::get;
use axum::{Json, Router};
use mariner_core::services::{
    HlsService, HlsSessionOptions, RemuxService, ShareService, StreamService, TranscodeService,
    Viewer,
};
use mariner_core::ModelError;
use mariner_core::ShareScope;
use mariner_core::{FilterField, FilterNode, FilterOperator, FilterValue};
use mariner_core::{ItemId, LibraryId, SeasonId, ShowId, SubtitleId};
use mariner_core::{SortDirection, SortField, SortKey};
use serde::Deserialize;
use utoipa::ToSchema;
/// Routes for share token management and guest access.
pub fn router() -> Router<crate::AppState> {
    Router::new()
        .route(
            "/api/v1/share-tokens",
            get(list_share_tokens).post(create_share_token),
        )
        .route(
            "/api/v1/share-tokens/:token",
            axum::routing::delete(revoke_share_token),
        )
        .route(
            "/api/v1/share-tokens/:token/purge",
            axum::routing::delete(purge_share_token),
        )
        // Guest access (no session required — the token IS the credential).
        .route("/api/v1/share/:token", get(get_share_scope))
        .route("/api/v1/share/:token/items", get(get_share_library_items))
        .route("/api/v1/share/:token/items/:id", get(get_share_item))
        // Guest TV browse (shows → seasons → episodes).
        .route("/api/v1/share/:token/shows/:id", get(get_guest_show))
        .route(
            "/api/v1/share/:token/seasons/:id/items",
            get(get_guest_season_items),
        )
        // Guest artwork (the local image cache is session-gated; guests need
        // their own token-scoped proxy).
        .route(
            "/api/v1/share/:token/items/:id/images/:kind",
            get(get_guest_item_image),
        )
        .route(
            "/api/v1/share/:token/shows/:id/images/:kind",
            get(get_guest_show_image),
        )
        .route(
            "/api/v1/share/:token/seasons/:id/images/:kind",
            get(get_guest_season_image),
        )
        .route(
            "/api/v1/share/:token/items/:id/technical-info",
            get(get_guest_technical_info),
        )
        // Guest subtitles (list + serve WebVTT for the native <track> element).
        .route(
            "/api/v1/share/:token/items/:id/subtitles",
            get(get_guest_subtitles),
        )
        .route(
            "/api/v1/share/:token/items/:id/subtitles/:track_id",
            get(get_guest_subtitle_track),
        )
        .route(
            "/api/v1/share/:token/items/:id/stream",
            get(guest_stream).head(guest_stream),
        )
        // Guest HLS (token-bound, no playback state).
        .route("/api/v1/share/:token/items/:id/hls", get(guest_hls_session))
        .route(
            "/api/v1/share/:token/hls/:session_id",
            axum::routing::delete(guest_end_hls_session),
        )
        .route(
            "/api/v1/share/:token/hls/:session_id/*path",
            get(guest_serve_hls_file).head(guest_serve_hls_file),
        )
}

/// Body for `POST /api/v1/share-tokens`.
#[derive(Debug, Deserialize, ToSchema)]
pub struct CreateShareTokenRequest {
    /// `"library"`, `"item"`, or `"server"` — what the token grants access to.
    pub scope_type: String,
    /// The library or item id, matching `scope_type`; omitted for server tokens.
    #[serde(default)]
    pub scope_id: Option<String>,
    /// Optional token lifetime in seconds from creation; null = never expires.
    /// Must be at least 60 seconds when present.
    #[serde(default)]
    pub expires_in_seconds: Option<i64>,
}

/// A library/item token requires a non-empty `scope_id`; a missing one is a 422.
fn require_scope_id<'a>(
    scope_id: &'a Option<String>,
    scope_type: &str,
) -> Result<&'a str, ApiError> {
    scope_id
        .as_deref()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            ApiError::Model(ModelError::InvalidFieldValue {
                field_name: "scope_id".into(),
                message: format!("scope_id is required for '{scope_type}' tokens"),
            })
        })
}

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

/// List the calling admin's share tokens, newest first — including revoked
/// and expired ones so outstanding share links stay visible. Admin only.
#[utoipa::path(
    get,
    path = "/api/v1/share-tokens",
    responses(
        (status = 200, description = "The admin's share tokens", body = Vec<ShareTokenResponse>),
        (status = 401, description = "Authentication required"),
        (status = 403, description = "Admin only"),
        (status = 500, description = "Internal server error"),
    ),
    tag = "share-tokens"
)]
async fn list_share_tokens(
    State(state): State<crate::AppState>,
    auth: AuthUser,
) -> Result<Json<Vec<ShareTokenResponse>>, ApiError> {
    require_admin(&auth)?;

    let tokens = state.share_service.list_by_creator(auth.id()).await?;
    Ok(Json(
        tokens.iter().map(ShareTokenResponse::from_token).collect(),
    ))
}

/// Issue a signed, time-limited share token scoped to one library, one item,
/// or the whole server. Admin only.
///
/// The returned token value is the share link secret — embed it in a link
/// like `{base_url}/share/{token}` and send it to the guest.
#[utoipa::path(
    post,
    path = "/api/v1/share-tokens",
    request_body = CreateShareTokenRequest,
    responses(
        (status = 201, description = "Share token created", body = ShareTokenResponse),
        (status = 401, description = "Authentication required"),
        (status = 403, description = "Admin only"),
        (status = 404, description = "Library or item not found (library/item scopes only)"),
        (status = 422, description = "Invalid scope_type or expiry"),
        (status = 500, description = "Internal server error"),
    ),
    tag = "share-tokens"
)]
async fn create_share_token(
    State(state): State<crate::AppState>,
    auth: AuthUser,
    Json(req): Json<CreateShareTokenRequest>,
) -> Result<(StatusCode, Json<ShareTokenResponse>), ApiError> {
    require_admin(&auth)?;

    let token = match req.scope_type.as_str() {
        "library" => {
            let scope_id = require_scope_id(&req.scope_id, "library")?;
            state
                .share_service
                .create_library_token(
                    auth.id(),
                    LibraryId::parse_str(scope_id)?,
                    req.expires_in_seconds,
                )
                .await?
        }
        "item" => {
            let scope_id = require_scope_id(&req.scope_id, "item")?;
            state
                .share_service
                .create_item_token(
                    auth.id(),
                    ItemId::parse_str(scope_id)?,
                    req.expires_in_seconds,
                )
                .await?
        }
        "server" => {
            state
                .share_service
                .create_server_token(auth.id(), req.expires_in_seconds)
                .await?
        }
        other => {
            return Err(ApiError::Model(ModelError::InvalidFieldValue {
                field_name: "scope_type".into(),
                message: format!(
                    "unknown scope type: {other} (expected 'library', 'item' or 'server')"
                ),
            }));
        }
    };

    tracing::info!(
        created_by = %auth.id(),
        scope = %token.scope.as_str(),
        "share token created"
    );

    Ok((
        StatusCode::CREATED,
        Json(ShareTokenResponse::from_token(&token)),
    ))
}

/// Revoke a share token immediately — independent of its natural expiry
/// (the "oops, shared the wrong thing" case). Admin only.
/// Idempotent for already-revoked tokens; 401 when the token never existed.
#[utoipa::path(
    delete,
    path = "/api/v1/share-tokens/{token}",
    params(
        ("token" = String, Path, description = "The share token to revoke"),
    ),
    responses(
        (status = 200, description = "Share token revoked"),
        (status = 401, description = "Authentication required, or share token not found"),
        (status = 403, description = "Admin only"),
        (status = 500, description = "Internal server error"),
    ),
    tag = "share-tokens"
)]
async fn revoke_share_token(
    State(state): State<crate::AppState>,
    auth: AuthUser,
    Path(token): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    require_admin(&auth)?;

    state.share_service.revoke(&token).await?;

    tracing::info!(
        revoked_by = %auth.id(),
        "share token revoked"
    );

    Ok(Json(serde_json::json!({"status": "revoked"})))
}

/// Hard-delete a share token — removes the row entirely, so the admin's
/// oversight view forgets the link ever existed. Admin only.
///
/// Revocation (the plain `DELETE /share-tokens/{token}`) keeps the row with
/// `revoked_at` set; purge is for when the link should be forgotten, not just
/// killed. 401 when the token never existed.
#[utoipa::path(
    delete,
    path = "/api/v1/share-tokens/{token}/purge",
    params(
        ("token" = String, Path, description = "The share token to delete"),
    ),
    responses(
        (status = 200, description = "Share token deleted"),
        (status = 401, description = "Authentication required, or share token not found"),
        (status = 403, description = "Admin only"),
        (status = 500, description = "Internal server error"),
    ),
    tag = "share-tokens"
)]
async fn purge_share_token(
    State(state): State<crate::AppState>,
    auth: AuthUser,
    Path(token): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    require_admin(&auth)?;

    state.share_service.delete_token(&token).await?;

    tracing::info!(
        deleted_by = %auth.id(),
        "share token deleted"
    );

    Ok(Json(serde_json::json!({"status": "deleted"})))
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
    tag = "share"
)]
async fn get_share_scope(
    State(state): State<crate::AppState>,
    Path(token): Path<String>,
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
                .browse_service
                .get_item(item_id, None, None, false)
                .await?;
            Ok(Json(GuestShareResponse::for_item(
                ItemResponse::from_enriched(&item),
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
    tag = "share"
)]
async fn get_share_library_items(
    State(state): State<crate::AppState>,
    Path(token): Path<String>,
    Query(params): Query<GuestItemsQuery>,
) -> Result<Json<PaginatedLibraryItemsResponse>, ApiError> {
    let token = state.share_service.validate(&token).await?;

    // Resolve the library to browse from the token kind.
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
            // Confirm the library exists so a server token cannot probe
            // arbitrary ids for a 200/404 oracle.
            state.library_service.get_by_id(id.clone(), None).await?;
            id
        }
        // An item token can never browse the containing library.
        ShareScope::Item => return Err(ApiError::Model(ModelError::ShareTokenScopeMismatch)),
    };

    let (offset, limit) = clamp_pagination(PaginationParams {
        offset: params.offset,
        limit: params.limit,
    });
    // A non-empty `q` is a case-insensitive title search, run through the same
    // compound engine the library grid uses. Bound the length so a caller
    // can't hand the engine an arbitrarily large match pattern.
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

    Ok(Json(PaginatedLibraryItemsResponse::from_result(result)))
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
    tag = "share"
)]
async fn get_share_item(
    State(state): State<crate::AppState>,
    Path((token, id)): Path<(String, String)>,
) -> Result<Json<ItemResponse>, ApiError> {
    let item_id = ItemId::parse_str(&id)?;
    state
        .share_service
        .validate_scope_for_item(&token, item_id.clone())
        .await?;

    let item = state
        .browse_service
        .get_item(item_id, None, None, false)
        .await?;
    Ok(Json(ItemResponse::from_enriched(&item)))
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
    tag = "share"
)]
// Axum extractor parameters — a params struct would need manual
// `FromRequestParts` plumbing for no caller benefit (acknowledges the
// ergonomics wart and accepts it here; same as `stream_item`).
#[allow(clippy::too_many_arguments)]
async fn guest_stream(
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

    // Validate the token BEFORE consuming rate-limit budget: an invalid token
    // must 401, and an attacker-supplied garbage token must never burn a
    // limiter key (that path is the `MAX_KEYS` fail-closed DoS vector).
    share
        .validate_scope_for_item(&token, item_id.clone())
        .await?;

    // Bounded guest stream access: a share link is bearer access, so per-token
    // rate limiting caps how fast any single link can drive the transcode/remux
    // machinery.
    match state.guest_stream_rate_limiter.check(&token) {
        Ok(()) => {}
        Err(retry_after) => {
            return Err(ApiError::TooManyRequests(format!(
                "too many requests — retry in {retry_after}s"
            )));
        }
    }

    // Guests carry no per-user content restriction — the token's scope IS the
    // access control (an admin explicitly chose what to share), so the grant
    // check is skipped (viewer = None). `may_build = false`: guests consume
    // the remux cache but never spawn remux jobs (see `serving_plan`).
    let meta = stream.resolve_metadata(item_id.clone(), None, None).await?;

    serve_media(
        &transcode,
        &remux,
        item_id,
        meta,
        range_value,
        query,
        method,
        false,
    )
    .await
}

/// Cached technical info for an item through a share token. The item must fall
/// inside the token's scope. Read-only: guests never trigger a probe (that
/// would let any share link spawn ffprobe work), so an unprobed item returns
/// the empty shape and the guest player falls back to HLS. No session required.
#[utoipa::path(
    get,
    path = "/api/v1/share/{token}/items/{id}/technical-info",
    params(
        ("token" = String, Path, description = "The share token from the share link"),
        ("id" = String, Path, description = "Media item id"),
    ),
    responses(
        (status = 200, description = "Probed technical data (empty shape when unprobed)", body = TechnicalInfoResponse),
        (status = 401, description = "Unknown, expired, or revoked token"),
        (status = 403, description = "Item outside the token's scope"),
        (status = 404, description = "Item not found"),
        (status = 500, description = "Internal server error"),
    ),
    tag = "share"
)]
async fn get_guest_technical_info(
    State(state): State<crate::AppState>,
    Path((token, id)): Path<(String, String)>,
) -> Result<Json<TechnicalInfoResponse>, ApiError> {
    let item_id = ItemId::parse_str(&id)?;
    state
        .share_service
        .validate_scope_for_item(&token, item_id.clone())
        .await?;

    let detail = state
        .browse_service
        .get_technical_info(item_id, None, None, false)
        .await?;
    match detail {
        Some(detail) => Ok(Json(TechnicalInfoResponse::from_detail(&detail))),
        None => Ok(Json(TechnicalInfoResponse::empty())),
    }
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
        ("client_session_id" = Option<String>, Query, description = "The client's per-tab/device identity: a new session from the same client replaces its previous session; other clients' sessions are left running.")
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
    tag = "share"
)]
async fn guest_hls_session(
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

    // Same per-token bound as guest direct streaming: a share link is bearer
    // access, so cap how fast one link can drive the transcode machinery.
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
            ))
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

    let started = hls
        .start_guest_session(
            &stream,
            item_id,
            token.clone(),
            HlsSessionOptions {
                start_seconds,
                client_id: query.client_session_id,
                party_id: None,
                per_user_permit_key: None,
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
    ),
    responses(
        (status = 204, description = "Session ended"),
        (status = 401, description = "Unknown, expired, or revoked token"),
        (status = 404, description = "Session not found or not owned by the token"),
        (status = 500, description = "Internal server error"),
    ),
    tag = "share"
)]
async fn guest_end_hls_session(
    State(state): State<crate::AppState>,
    Path((token, session_id)): Path<(String, String)>,
) -> Result<StatusCode, ApiError> {
    state.share_service.validate(&token).await?;
    state
        .hls_service
        .end_guest_session(&session_id, &token)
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
    tag = "share"
)]
async fn guest_serve_hls_file(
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
    serve_hls_session_file(&state.hls_service, &session_id, &file_path).await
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
    tag = "share"
)]
async fn get_guest_show(
    State(state): State<crate::AppState>,
    Path((token, id)): Path<(String, String)>,
) -> Result<Json<ShowDetailResponse>, ApiError> {
    // Validate the token BEFORE resolving the show (401 ahead of any 404).
    let validated = state.share_service.validate(&token).await?;
    let show_id = ShowId::parse_str(&id)?;
    let detail = state.show_service.get_show(show_id, None).await?;
    ShareService::ensure_library_in_scope(&validated, &detail.show.library_id)?;
    Ok(Json(ShowDetailResponse::from_detail(&detail)))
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
    tag = "share"
)]
async fn get_guest_season_items(
    State(state): State<crate::AppState>,
    Path((token, id)): Path<(String, String)>,
    Query(params): Query<PaginationParams>,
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
    Ok(Json(PaginatedItemsResponse::from_result(result)))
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
    tag = "share"
)]
async fn get_guest_item_image(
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
    tag = "share"
)]
async fn get_guest_show_image(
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
    tag = "share"
)]
async fn get_guest_season_image(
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
    tag = "share"
)]
async fn get_guest_subtitles(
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
    tag = "share"
)]
async fn get_guest_subtitle_track(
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_helpers::body_json;
    use axum::body::Body;
    use axum::http::Request;
    use mariner_core::LibraryType;
    use mariner_core::{self, NewShareToken};
    use serde_json::json;
    use tower::util::ServiceExt;

    /// Seed an admin session, two libraries, and an item in each.
    /// Returns (state, admin_token, lib_a_id, item_a_id, item_b_id, db).
    async fn seed() -> (
        crate::AppState,
        String,
        LibraryId,
        ItemId,
        ItemId,
        mariner_core::test_support::TestDb,
    ) {
        let db = mariner_core::test_support::test_db().await;
        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);

        let admin = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .expect("register admin");
        let admin_token = state
            .auth_service
            .create_session(admin.id)
            .await
            .expect("admin session");

        let t = mariner_core::test_support::now_secs();
        let lib_a = mariner_core::test_support::seed_library(
            &db.handle,
            "Shared A",
            LibraryType::Movie,
            "",
        )
        .await;

        async fn insert_item(
            handle: &mariner_core::write_actor::WriteActorHandle,
            path: &str,
            lib: LibraryId,
            t: i64,
        ) -> ItemId {
            mariner_core::test_support::seed_media_item_with(
                handle,
                &lib,
                path,
                mariner_core::test_support::SeedMediaItemOptions {
                    size: 1024,
                    mtime: t,
                    created_at: t,
                    updated_at: t,
                    ..Default::default()
                },
            )
            .await
            .id
        }

        let item_a = insert_item(&db.handle, "/media/a.mp4", lib_a.id.clone(), t).await;

        let lib_b =
            mariner_core::test_support::seed_library(&db.handle, "Other B", LibraryType::Movie, "")
                .await;
        let item_b = insert_item(&db.handle, "/media/b.mp4", lib_b.id, t).await;

        (state, admin_token, lib_a.id, item_a, item_b, db)
    }

    fn test_app(state: crate::AppState) -> axum::Router {
        crate::create_router(state, Vec::new())
    }

    /// The admin seeded by [`seed`] is always the first user.
    async fn admin_id(state: &crate::AppState) -> mariner_core::UserId {
        state.user_service.list_users().await.expect("list users")[0]
            .id
            .clone()
    }

    /// Create a library token via the API and return its value.
    async fn create_library_token_via_api(
        state: &crate::AppState,
        admin_token: &str,
        library_id: LibraryId,
    ) -> String {
        let app = test_app(state.clone());
        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/share-tokens")
                    .header("cookie", format!("mariner_session={admin_token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({"scope_type": "library", "scope_id": library_id.to_string()})
                            .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::CREATED);
        body_json(res).await["token"].as_str().unwrap().to_owned()
    }

    #[tokio::test]
    async fn admin_creates_library_share_token() {
        let (state, admin_token, lib_a, _, _, _db) = seed().await;
        let app = test_app(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/share-tokens")
                    .header("cookie", format!("mariner_session={admin_token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({"scope_type": "library", "scope_id": lib_a.to_string()}).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::CREATED);
        let body = body_json(res).await;
        assert_eq!(body["scope_type"], "library");
        assert_eq!(body["library_id"], lib_a.to_string());
        assert!(body["expires_at"].is_null(), "no expiry by default");
        assert!(body["revoked_at"].is_null());
        let token = body["token"].as_str().expect("token returned");
        assert!(!token.is_empty());
    }

    #[tokio::test]
    async fn admin_creates_item_share_token() {
        let (state, admin_token, _, item_a, _, _db) = seed().await;
        let app = test_app(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/share-tokens")
                    .header("cookie", format!("mariner_session={admin_token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({"scope_type": "item", "scope_id": item_a.to_string()}).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::CREATED);
        let body = body_json(res).await;
        assert_eq!(body["scope_type"], "item");
        assert_eq!(body["item_id"], item_a.to_string());
        assert!(body["library_id"].is_null());
    }

    #[tokio::test]
    async fn standard_user_cannot_create_share_tokens() {
        let (state, _admin_token, lib_a, _, _, _db) = seed().await;
        let std_user = state
            .user_service
            .create_user("bob", "bobpass1", None, false)
            .await
            .expect("create bob");
        let bob_token = state
            .auth_service
            .create_session(std_user.id)
            .await
            .expect("bob session");
        let app = test_app(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/share-tokens")
                    .header("cookie", format!("mariner_session={bob_token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({"scope_type": "library", "scope_id": lib_a.to_string()}).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn admin_share_token_endpoints_require_auth() {
        let (state, _, _, _, _, _db) = seed().await;
        let app = test_app(state);

        for (method, uri) in [
            ("GET", "/api/v1/share-tokens"),
            ("POST", "/api/v1/share-tokens"),
            ("DELETE", "/api/v1/share-tokens/some-token"),
        ] {
            let res = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method(method)
                        .uri(uri)
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(
                res.status(),
                StatusCode::UNAUTHORIZED,
                "{method} {uri} must require auth"
            );
        }
    }

    #[tokio::test]
    async fn create_token_with_unknown_scope_type_is_422() {
        let (state, admin_token, _, _, _, _db) = seed().await;
        let app = test_app(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/share-tokens")
                    .header("cookie", format!("mariner_session={admin_token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({"scope_type": "collection", "scope_id": "1"}).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    }

    #[tokio::test]
    async fn create_token_for_missing_library_is_404() {
        let (state, admin_token, _, _, _, _db) = seed().await;
        let app = test_app(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/share-tokens")
                    .header("cookie", format!("mariner_session={admin_token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({"scope_type": "library", "scope_id": "00000000-0000-4000-8000-000000000000"}).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn admin_lists_own_tokens() {
        let (state, admin_token, lib_a, _, _, _db) = seed().await;
        let token = create_library_token_via_api(&state, &admin_token, lib_a).await;
        let app = test_app(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/share-tokens")
                    .header("cookie", format!("mariner_session={admin_token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        let list = body.as_array().expect("array");
        assert!(
            list.iter().any(|t| t["token"] == token),
            "issued token must appear in the admin's list"
        );
    }

    #[tokio::test]
    async fn admin_revokes_token_then_guest_is_rejected() {
        let (state, admin_token, lib_a, _, _, _db) = seed().await;
        let token = create_library_token_via_api(&state, &admin_token, lib_a).await;

        let app = test_app(state.clone());
        let res = app
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri(format!("/api/v1/share-tokens/{token}"))
                    .header("cookie", format!("mariner_session={admin_token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);

        // The revoked-but-not-expired token is now rejected for guests.
        let app = test_app(state);
        let res = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/share/{token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn revoking_nonexistent_token_is_unauthorized() {
        let (state, admin_token, _, _, _, _db) = seed().await;
        let app = test_app(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri("/api/v1/share-tokens/no-such-token")
                    .header("cookie", format!("mariner_session={admin_token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        // Unknown tokens are rejected as unauthorized — the same status as
        // expired and revoked tokens (all three are invalid credentials).
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn guest_library_token_resolves_to_library() {
        let (state, admin_token, lib_a, _, _, _db) = seed().await;
        let token = create_library_token_via_api(&state, &admin_token, lib_a.clone()).await;
        let app = test_app(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/share/{token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["scope_type"], "library");
        assert_eq!(body["library"]["id"], lib_a.to_string());
        assert!(body["item"].is_null());
    }

    #[tokio::test]
    async fn guest_item_token_resolves_to_item() {
        let (state, _admin_token, _, item_a, _, _db) = seed().await;
        let token = state
            .share_service
            .create_item_token(admin_id(&state).await, item_a.clone(), None)
            .await
            .expect("create item token")
            .token;
        let app = test_app(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/share/{token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["scope_type"], "item");
        assert_eq!(body["item"]["id"], item_a.to_string());
        assert!(body["library"].is_null());
    }

    #[tokio::test]
    async fn guest_library_token_lists_only_that_library() {
        let (state, admin_token, lib_a, item_a, item_b, _db) = seed().await;
        let token = create_library_token_via_api(&state, &admin_token, lib_a).await;
        let app = test_app(state);

        // The library listing shows only the shared library's item.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/share/{token}/items"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        let items = body["items"].as_array().expect("items array");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["item"]["id"], item_a.to_string());

        // An item from the other library is outside the scope → 403.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/share/{token}/items/{item_b}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(
            res.status(),
            StatusCode::FORBIDDEN,
            "library token must not grant items from another library"
        );

        let res = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/share/{token}/items/{item_a}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn item_scoped_token_cannot_browse_the_containing_library() {
        let (state, _admin_token, _, item_a, _, _db) = seed().await;
        let token = state
            .share_service
            .create_item_token(admin_id(&state).await, item_a.clone(), None)
            .await
            .expect("create item token")
            .token;
        let app = test_app(state);

        // Browsing the library with an item token → 403 (an item token cannot
        // browse the containing library).
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/share/{token}/items"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);

        let res = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/share/{token}/items/{item_a}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn library_token_for_missing_item_returns_404() {
        let (state, admin_token, lib_a, _, _, _db) = seed().await;
        let token = create_library_token_via_api(&state, &admin_token, lib_a).await;
        let app = test_app(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!(
                        "/api/v1/share/{token}/items/00000000-0000-4000-8000-000000000000"
                    ))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        // The single-column scope lookup reports a missing item as 404
        // (MediaItemNotFound), never 403 — the guest must not learn whether
        // the id is out of scope or simply gone.
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn expired_token_is_rejected() {
        let (state, _, lib_a, _, _, db) = seed().await;
        let admin = admin_id(&state).await;

        // Insert a token whose expiry is already in the past.
        let now = mariner_core::test_support::now_secs();
        let expired = mariner_core::models::share_token::insert(
            &db.handle,
            &NewShareToken {
                token: "expired-test-token".to_owned(),
                scope: ShareScope::Library,
                library_id: Some(lib_a),
                item_id: None,
                created_by: admin,
                created_at: now - 1000,
                expires_at: Some(now - 1),
            },
        )
        .await
        .expect("insert expired token");

        let app = test_app(state);
        let res = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/share/{}", expired.token))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn unknown_token_is_rejected() {
        let (state, _, _, _, _, _db) = seed().await;
        let app = test_app(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/share/not-a-real-token")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn guest_stream_serves_scoped_item_and_blocks_out_of_scope() {
        let (state, admin_token, lib_a, item_a, item_b, _db) = seed().await;
        let token = create_library_token_via_api(&state, &admin_token, lib_a).await;

        // A real file on disk for item_a so the stream can serve it.
        let dir = tempfile::tempdir().expect("tempdir");
        let file_path = dir.path().join("a.mp4");
        std::fs::write(&file_path, vec![0u8; 1024]).expect("write file");
        _db.handle
            .update(
                mariner_core::write_actor::WritePriority::Low,
                mariner_core::write_actor::TableName::MediaItems,
                vec!["path"],
                vec![mariner_core::write_actor::SqlValue::text(
                    file_path.to_string_lossy().to_string(),
                )],
                vec!["id"],
                vec![mariner_core::write_actor::SqlValue::text(
                    item_a.to_string(),
                )],
            )
            .await
            .expect("update item path");

        let app = test_app(state);

        // Scoped item streams (200 with Content-Length — direct play).
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/share/{token}/items/{}/stream", item_a))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert!(res.headers().get(header::CONTENT_LENGTH).is_some());

        // Out-of-scope item stream → 403.
        let res = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/share/{token}/items/{}/stream", item_b))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn guest_hls_end_requires_a_valid_token() {
        let (state, _, _, _, _, _db) = seed().await;
        let app = test_app(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri("/api/v1/share/not-a-real-token/hls/some-session")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn guest_hls_serve_requires_a_valid_token() {
        let (state, _, _, _, _, _db) = seed().await;
        let app = test_app(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/share/not-a-real-token/hls/some-session/master.m3u8")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn guest_hls_end_rejects_a_foreign_session() {
        let (state, admin_token, lib_a, _, _, _db) = seed().await;
        let token = create_library_token_via_api(&state, &admin_token, lib_a).await;
        let app = test_app(state);

        // A valid token that does not own the session → 404 (never confirms
        // whether the session exists).
        let res = app
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri(format!(
                        "/api/v1/share/{token}/hls/00000000-0000-4000-8000-000000000000"
                    ))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
    }

    /// Create a server-scoped token via the API and return its value.
    async fn create_server_token_via_api(state: &crate::AppState, admin_token: &str) -> String {
        let app = test_app(state.clone());
        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/share-tokens")
                    .header("cookie", format!("mariner_session={admin_token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(json!({"scope_type": "server"}).to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::CREATED);
        body_json(res).await["token"].as_str().unwrap().to_owned()
    }

    #[tokio::test]
    async fn admin_creates_server_token_without_a_scope_id() {
        let (state, admin_token, _, _, _, _db) = seed().await;
        let app = test_app(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/share-tokens")
                    .header("cookie", format!("mariner_session={admin_token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(json!({"scope_type": "server"}).to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::CREATED);
        let body = body_json(res).await;
        assert_eq!(body["scope_type"], "server");
        assert!(body["library_id"].is_null());
        assert!(body["item_id"].is_null());
    }

    #[tokio::test]
    async fn library_token_without_a_scope_id_is_422() {
        let (state, admin_token, _, _, _, _db) = seed().await;
        let app = test_app(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/share-tokens")
                    .header("cookie", format!("mariner_session={admin_token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(json!({"scope_type": "library"}).to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    }

    #[tokio::test]
    async fn server_token_resolves_to_all_libraries() {
        let (state, admin_token, lib_a, _, _, _db) = seed().await;
        let token = create_server_token_via_api(&state, &admin_token).await;
        let app = test_app(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/share/{token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["scope_type"], "server");
        assert!(body["library"].is_null());
        assert!(body["item"].is_null());
        let libraries = body["libraries"].as_array().expect("libraries array");
        assert!(
            libraries.iter().any(|l| l["id"] == lib_a.to_string()),
            "the shared server must list the seeded library"
        );
    }

    #[tokio::test]
    async fn server_token_browses_a_chosen_library() {
        let (state, admin_token, lib_a, item_a, _, _db) = seed().await;
        let token = create_server_token_via_api(&state, &admin_token).await;
        let app = test_app(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/share/{token}/items?library_id={lib_a}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        let items = body["items"].as_array().expect("items array");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["item"]["id"], item_a.to_string());
    }

    #[tokio::test]
    async fn server_token_items_require_a_library_id() {
        let (state, admin_token, _, _, _, _db) = seed().await;
        let token = create_server_token_via_api(&state, &admin_token).await;
        let app = test_app(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/share/{token}/items"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    }

    #[tokio::test]
    async fn guest_library_token_browses_show_and_season() {
        use mariner_core::{NewTvSeason, NewTvShow};

        let db = mariner_core::test_support::test_db().await;
        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
        let admin = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .expect("register admin");
        let admin_token = state
            .auth_service
            .create_session(admin.id)
            .await
            .expect("admin session");

        let t = mariner_core::test_support::now_secs();
        let lib =
            mariner_core::test_support::seed_library(&db.handle, "TV", LibraryType::Tv, "").await;
        let show = mariner_core::test_support::insert_tv_show(
            &db.handle,
            &NewTvShow {
                library_id: lib.id.clone(),
                title: "The Show".to_owned(),
                provider_id: None,
                provider: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("seed show");
        let season = mariner_core::test_support::insert_tv_season(
            &db.handle,
            &NewTvSeason {
                show_id: show.id.clone(),
                season_number: 1,
                provider_id: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("seed season");
        let episode = mariner_core::models::media_item::insert(
            &db.handle,
            &mariner_core::NewMediaItem::builder()
                .library_id(lib.id.clone())
                .path("/tv/the-show/s01e01.mkv".to_owned())
                .size(1_000)
                .mtime(t)
                .season_id(Some(season.id.clone()))
                .episode_number(Some(1))
                .album_id(None)
                .track_number(None)
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("valid NewMediaItem"),
        )
        .await
        .expect("seed episode");

        let token = create_library_token_via_api(&state, &admin_token, lib.id.clone()).await;
        let app = test_app(state.clone());

        // Show detail resolves with its seasons.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/share/{token}/shows/{}", show.id))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["show"]["title"], "The Show");
        assert_eq!(body["seasons"].as_array().unwrap().len(), 1);

        // Season episodes list the episode (which is a playable media item).
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/share/{token}/seasons/{}/items", season.id))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["total"], 1);
        assert_eq!(body["items"][0]["id"], episode.id.to_string());

        // An item token covers exactly one item — it cannot browse the show.
        let item_token = state
            .share_service
            .create_item_token(admin_id(&state).await, episode.id.clone(), None)
            .await
            .expect("item token")
            .token;
        let res = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/share/{item_token}/shows/{}", show.id))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn guest_library_search_filters_results() {
        let (state, admin_token, lib_a, _, _, _db) = seed().await;
        let token = create_library_token_via_api(&state, &admin_token, lib_a).await;
        let app = test_app(state);

        // Unfiltered listing has the seeded item.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/share/{token}/items"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(body_json(res).await["total"], 1);

        // A non-matching title search returns nothing.
        let res = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/share/{token}/items?q=zzz-no-such-title"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(body_json(res).await["total"], 0);
    }

    #[tokio::test]
    async fn guest_subtitles_reject_an_out_of_scope_item() {
        let (state, admin_token, lib_a, _, item_b, _db) = seed().await;
        let token = create_library_token_via_api(&state, &admin_token, lib_a).await;
        let app = test_app(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/share/{token}/items/{item_b}/subtitles"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
    }
}
