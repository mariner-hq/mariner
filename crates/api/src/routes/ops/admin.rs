//! Admin aggregate endpoints — duplicates, media health, the manual
//! metadata-resolve flow, and the active-playback-session inspector. Everything
//! is computed from real state on demand; nothing is stored or fabricated.

use crate::error::ApiError;
use crate::middleware::{AuthUser, require_admin};
use crate::routes::dto::{
    ActiveSessionsResponse, ApplyShowMetadataResponse, BucketSplitResponse, DuplicateGroupResponse,
    DuplicateResolutionAction, DuplicateResolutionResponse, EpisodeGapsResponse,
    HealthGroupResponse, HealthItemResponse, HealthReason, HealthReportBuckets,
    HealthReportResponse, LibraryMountsResponse, LibraryPipelineStatusResponse,
    MetadataCandidateResponse, MetadataHealthGroupResponse, MetadataHealthItemResponse,
    MetadataProviderDefaults, MetadataProvidersResponse, MetadataRefreshStatusResponse,
    MissingMetadataResponse, NeedsReviewPageResponse, ProviderApplyRequest, ProviderSearchRequest,
    ResolveDuplicatesRequest, ScanCollisionsResponse, TrickplayGenerateResponse,
    UndoDuplicateResolutionRequest,
};
use axum::extract::{Path, Query, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use mariner_core::services::{
    DuplicateService, EnrichmentService, NeedsReviewKind, ResolveDuplicates, ServiceError,
    SessionDiagnosticsService, TrickplayService,
};
use mariner_core::{DuplicateAction, ItemId, LibraryId, ShowId};
use serde::Deserialize;
use utoipa::ToSchema;

// Used in #[utoipa::path] — not referenced in non-macro Rust code.
#[allow(unused_imports)]
use crate::error::ErrorBody;

/// Routes for `/api/v1/admin/*`.
pub fn router() -> Router<crate::AppState> {
    Router::new()
        .route("/api/v1/admin/sessions", get(list_active_sessions))
        .route("/api/v1/admin/duplicates", get(get_duplicates))
        .route("/api/v1/admin/duplicates/resolve", post(resolve_duplicates))
        .route(
            "/api/v1/admin/duplicates/resolved",
            get(get_resolved_duplicates),
        )
        .route(
            "/api/v1/admin/duplicates/undo",
            post(undo_duplicate_resolution),
        )
        .route("/api/v1/admin/health", get(get_health))
        .route("/api/v1/admin/library-mounts", get(get_library_mounts))
        .route("/api/v1/admin/needs-review", get(get_needs_review))
        .route(
            "/api/v1/admin/metadata/providers",
            get(get_metadata_providers),
        )
        .route(
            "/api/v1/admin/metadata/refresh/status",
            get(get_metadata_refresh_status),
        )
        .route(
            "/api/v1/admin/metadata/:item_id/search",
            axum::routing::post(search_metadata),
        )
        .route(
            "/api/v1/admin/shows/:show_id/metadata/search",
            axum::routing::post(search_show_metadata),
        )
        .route(
            "/api/v1/admin/trickplay/generate",
            axum::routing::post(generate_trickplay),
        )
}

#[derive(Clone, Default)]
struct InboundComplete(std::sync::Arc<std::sync::atomic::AtomicBool>);

impl InboundComplete {
    fn mark(&self) {
        self.0.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

pub(crate) fn apply_router() -> Router<crate::AppState> {
    Router::new()
        .route(
            "/api/v1/admin/metadata/:item_id/apply",
            post(apply_metadata),
        )
        .route(
            "/api/v1/admin/shows/:show_id/metadata/apply",
            post(apply_show_metadata),
        )
        .layer(axum::middleware::from_fn(inbound_deadline))
}

/// The same task polls extraction and the handler. Once the admin and body
/// are validated, core owns the preparation deadline and writer completion.
async fn inbound_deadline(
    mut req: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    let inbound = InboundComplete::default();
    req.extensions_mut().insert(inbound.clone());
    let request = next.run(req);
    tokio::pin!(request);
    match tokio::time::timeout(crate::routes::NON_STREAMING_REQUEST_TIMEOUT, &mut request).await {
        Ok(response) => response,
        Err(_) if inbound.0.load(std::sync::atomic::Ordering::Relaxed) => request.await,
        Err(_) => axum::http::StatusCode::REQUEST_TIMEOUT.into_response(),
    }
}

/// Body for the manual trickplay generation trigger (admin action).
#[derive(Debug, Deserialize, ToSchema)]
pub struct GenerateTrickplayRequest {
    /// Restrict the pass to one library; absent/null = every library.
    pub library_id: Option<String>,
}

/// How many items a single manual pass enqueues — the sweep's bounded batch
/// (https://github.com/mariner-hq/mariner-docs/blob/main/docs/features/trickplay.md). Oversized libraries take repeated passes.
const TRICKPLAY_PASS_BATCH: i64 = 500;

/// Upper bound on members resolved in one request — matches the group-member
/// cap so a single admin action can never drive an unbounded delete loop.
const MAX_RESOLVE_IDS: usize = 1_000;

/// Active playback sessions — the admin's "what is this session doing, and
/// why?" view.
///
/// Read-only: every field is copied from state the serving services already
/// own (the HLS session registry and the remux in-flight map), enriched with
/// the item/show/library names. The list is bounded (50 sessions, most recent
/// activity first) and never carries a share token, a raw filesystem path, or
/// credential material.
///
/// Covered: live HLS transcode sessions and in-flight remux jobs. Not
/// covered: direct play and HTTP transcode `/stream` requests (stateless
/// request/response streams with no server-side session) and offline downloads
/// (persisted rows served by `GET /api/v1/admin/downloads`). The response's
/// `coverage` block states this explicitly.
#[utoipa::path(
    get,
    path = "/api/v1/admin/sessions",
    tag = "admin",
    responses(
        (status = 200, description = "Bounded list of active playback sessions", body = ActiveSessionsResponse),
        (status = 401, description = "Authentication required"),
        (status = 403, description = "Admin only"),
    )
)]
async fn list_active_sessions(
    State(service): State<SessionDiagnosticsService>,
    auth: AuthUser,
) -> Result<Json<ActiveSessionsResponse>, ApiError> {
    require_admin(&auth)?;
    let listing = service.active_sessions().await?;
    Ok(Json(ActiveSessionsResponse::from_listing(&listing)))
}

/// Manually enqueue every probed item missing a fresh sprite — the admin's
/// "generate thumbnails now". Non-blocking: a saturated pool drops the
/// overflow and reports it. The DB is the queue, so repeated passes are
/// idempotent (freshness-guarded) and the pass size is bounded.
#[utoipa::path(
    post,
    path = "/api/v1/admin/trickplay/generate",
    tag = "admin",
    responses(
        (status = 200, description = "Generation pass accepted", body = TrickplayGenerateResponse),
        (status = 401, description = "Authentication required"),
        (status = 403, description = "Admin only"),
        (status = 404, description = "Library not found", body = ErrorBody),
        (status = 422, description = "Invalid library id", body = ErrorBody),
        (status = 503, description = "Trickplay not configured", body = ErrorBody),
    )
)]
async fn generate_trickplay(
    State(state): State<crate::AppState>,
    State(svc): State<Option<TrickplayService>>,
    auth: AuthUser,
    Json(req): Json<GenerateTrickplayRequest>,
) -> Result<Json<TrickplayGenerateResponse>, ApiError> {
    require_admin(&auth)?;
    let svc = svc.ok_or_else(|| {
        ApiError::ServiceUnavailable(
            "trickplay thumbnail generation is not configured on this server".into(),
        )
    })?;
    let library_id = match req.library_id.as_deref() {
        Some(id) => Some(LibraryId::parse_str(id)?),
        None => None,
    };
    // Verify the scoped library exists (404/422 like the status endpoint).
    if let Some(ref lid) = library_id {
        state.library_service.find_by_id(lid.clone()).await?;
    }
    let report = svc
        .generate_pending(library_id.as_ref(), TRICKPLAY_PASS_BATCH)
        .await?;
    Ok(Json(TrickplayGenerateResponse::from_report(
        req.library_id,
        &report,
    )))
}

/// Validate a provider id before it flows into a provider URL path.
///
/// Provider ids are provider-scoped tokens: the gateway prefixes them with
/// `{provider}-{type}-` and appends them to a fixed-host URL path, so the raw
/// id must be a single path-safe token — no whitespace/control chars and no
/// characters that change the URL's path/query/authority structure (`/`, `\\`,
/// `?`, `#`, `%`, or `..`). This is defense-in-depth for an admin-gated
/// surface (not cross-host SSRF — the host is fixed), and it keeps an
/// accidental paste from producing a malformed upstream URL.
pub(crate) fn validate_provider_id_shape(provider_id: &str) -> bool {
    if provider_id.trim() != provider_id || provider_id.is_empty() || provider_id.contains("..") {
        return false;
    }
    !provider_id
        .chars()
        .any(|c| c.is_control() || matches!(c, '/' | '\\' | '?' | '#' | '%' | ' '))
}

/// Probable duplicate files (same size + duration). Admin only.
#[utoipa::path(
    get,
    path = "/api/v1/admin/duplicates",
    tag = "admin",
    responses(
        (status = 200, description = "Duplicate groups", body = Vec<DuplicateGroupResponse>),
        (status = 401, description = "Authentication required"),
        (status = 403, description = "Admin only"),
    )
)]
async fn get_duplicates(
    State(service): State<DuplicateService>,
    auth: AuthUser,
) -> Result<Json<Vec<DuplicateGroupResponse>>, ApiError> {
    require_admin(&auth)?;
    let groups = service.list_unresolved(100, 20).await?;
    Ok(Json(
        groups
            .into_iter()
            .map(|(group, items)| DuplicateGroupResponse::from_group_and_items(&group, &items))
            .collect(),
    ))
}

/// Resolve a duplicate group — acknowledge (keep all) or remove the listed
/// members — recording it so the group never returns. Admin only.
#[utoipa::path(
    post,
    path = "/api/v1/admin/duplicates/resolve",
    request_body = ResolveDuplicatesRequest,
    tag = "admin",
    responses(
        (status = 200, description = "Group resolved", body = DuplicateResolutionResponse),
        (status = 401, description = "Authentication required"),
        (status = 403, description = "Admin only"),
        (status = 422, description = "Invalid action or item id"),
    )
)]
async fn resolve_duplicates(
    State(service): State<DuplicateService>,
    auth: AuthUser,
    Json(body): Json<ResolveDuplicatesRequest>,
) -> Result<Json<DuplicateResolutionResponse>, ApiError> {
    require_admin(&auth)?;
    if body.item_ids.len() > MAX_RESOLVE_IDS {
        return Err(ApiError::UnprocessableEntity(format!(
            "at most {MAX_RESOLVE_IDS} items may be resolved at once"
        )));
    }
    let action = match body.action {
        DuplicateResolutionAction::Acknowledge => DuplicateAction::Acknowledge,
        DuplicateResolutionAction::Remove => DuplicateAction::Remove,
    };
    let mut item_ids = Vec::with_capacity(body.item_ids.len());
    for id in &body.item_ids {
        item_ids.push(ItemId::parse_str(id)?);
    }
    let resolution = service
        .resolve(&ResolveDuplicates {
            group_key: body.group_key,
            action,
            item_ids,
            resolved_by: Some(auth.user.username.clone()),
        })
        .await?;
    Ok(Json(DuplicateResolutionResponse::from_resolution(
        &resolution,
    )))
}

/// Every resolved duplicate group, newest first — the admin's undo list.
#[utoipa::path(
    get,
    path = "/api/v1/admin/duplicates/resolved",
    tag = "admin",
    responses(
        (status = 200, description = "Resolved groups", body = Vec<DuplicateResolutionResponse>),
        (status = 401, description = "Authentication required"),
        (status = 403, description = "Admin only"),
    )
)]
async fn get_resolved_duplicates(
    State(service): State<DuplicateService>,
    auth: AuthUser,
) -> Result<Json<Vec<DuplicateResolutionResponse>>, ApiError> {
    require_admin(&auth)?;
    let resolved = service.list_resolved().await?;
    Ok(Json(
        resolved
            .iter()
            .map(DuplicateResolutionResponse::from_resolution)
            .collect(),
    ))
}

/// Undo a resolution so the group returns to the queue. Idempotent. Admin only.
#[utoipa::path(
    post,
    path = "/api/v1/admin/duplicates/undo",
    request_body = UndoDuplicateResolutionRequest,
    tag = "admin",
    responses(
        (status = 204, description = "Resolution reverted (or was not set)"),
        (status = 401, description = "Authentication required"),
        (status = 403, description = "Admin only"),
    )
)]
async fn undo_duplicate_resolution(
    State(service): State<DuplicateService>,
    auth: AuthUser,
    Json(body): Json<UndoDuplicateResolutionRequest>,
) -> Result<axum::http::StatusCode, ApiError> {
    require_admin(&auth)?;
    service.undo(&body.group_key).await?;
    Ok(axum::http::StatusCode::NO_CONTENT)
}

/// Per-library mount circuit-breaker state — state, last error, last probe,
/// and next scheduled retry. Admin only; read-only.
#[utoipa::path(
    get,
    path = "/api/v1/admin/library-mounts",
    tag = "admin",
    responses(
        (status = 200, description = "Mount-health snapshot", body = LibraryMountsResponse),
        (status = 401, description = "Authentication required"),
        (status = 403, description = "Admin only"),
    )
)]
async fn get_library_mounts(
    State(state): State<crate::AppState>,
    auth: AuthUser,
) -> Result<Json<LibraryMountsResponse>, ApiError> {
    require_admin(&auth)?;
    let response = match &state.mount_health {
        Some(health) => LibraryMountsResponse::new(true, &health.snapshot()),
        None => LibraryMountsResponse::new(false, &[]),
    };
    Ok(Json(response))
}

/// Aggregate media health: missing items, needs-review items, per-library
/// pipeline status. Admin only.
#[utoipa::path(
    get,
    path = "/api/v1/admin/health",
    tag = "admin",
    responses(
        (status = 200, description = "Health report", body = HealthReportResponse),
        (status = 401, description = "Authentication required"),
        (status = 403, description = "Admin only"),
    )
)]
async fn get_health(
    State(state): State<crate::AppState>,
    auth: AuthUser,
) -> Result<Json<HealthReportResponse>, ApiError> {
    require_admin(&auth)?;

    let health = state.system_service.media_health().await?;

    // True totals: the row lists are capped at 50, the counts are not.
    let missing = HealthGroupResponse::new(
        health.missing_total,
        health
            .missing_rows
            .iter()
            .map(|i| HealthItemResponse::from_item(i, HealthReason::Missing))
            .collect(),
    );
    let needs_review = BucketSplitResponse::new(
        MetadataHealthGroupResponse::new(
            health.needs_review_total,
            health
                .needs_review_rows
                .iter()
                .map(MetadataHealthItemResponse::from_missing_item)
                .collect(),
        ),
        MetadataHealthGroupResponse::new(
            health.needs_review_show_total,
            health
                .needs_review_show_rows
                .iter()
                .map(MetadataHealthItemResponse::from_missing_show)
                .collect(),
        ),
    );
    let fallback = BucketSplitResponse::new(
        MetadataHealthGroupResponse::new(
            health.fallback_total,
            health
                .fallback_rows
                .iter()
                .map(MetadataHealthItemResponse::from_missing_item)
                .collect(),
        ),
        MetadataHealthGroupResponse::new(
            health.fallback_show_total,
            health
                .fallback_show_rows
                .iter()
                .map(MetadataHealthItemResponse::from_missing_show)
                .collect(),
        ),
    );
    let missing_metadata = MissingMetadataResponse::new(
        MetadataHealthGroupResponse::new(
            health.item_meta_total,
            health
                .item_meta_rows
                .iter()
                .map(MetadataHealthItemResponse::from_missing_item)
                .collect(),
        ),
        MetadataHealthGroupResponse::new(
            health.show_meta_total,
            health
                .show_meta_rows
                .iter()
                .map(MetadataHealthItemResponse::from_missing_show)
                .collect(),
        ),
    );

    let unmatched = BucketSplitResponse::new(
        MetadataHealthGroupResponse::new(
            health.unmatched_total,
            health
                .unmatched_rows
                .iter()
                .map(MetadataHealthItemResponse::from_missing_item)
                .collect(),
        ),
        MetadataHealthGroupResponse::new(
            health.unmatched_show_total,
            health
                .unmatched_show_rows
                .iter()
                .map(MetadataHealthItemResponse::from_missing_show)
                .collect(),
        ),
    );
    let collisions =
        ScanCollisionsResponse::from_rows(health.collision_total, &health.collision_rows);
    let episode_gaps =
        EpisodeGapsResponse::from_rows(health.episode_gap_total, &health.episode_gap_rows);
    Ok(Json(HealthReportResponse::new(
        mariner_core::util::now_secs().unwrap_or(0),
        HealthReportBuckets {
            missing,
            needs_review,
            fallback,
            unmatched,
            missing_metadata,
            collisions,
            episode_gaps,
            libraries: health
                .libraries
                .iter()
                .map(LibraryPipelineStatusResponse::from_library)
                .collect(),
        },
    )))
}

/// Query parameters for the paginated needs-review endpoint.
#[derive(Debug, Deserialize)]
pub struct NeedsReviewQuery {
    /// Column to page: `movie` or `tv`.
    pub r#type: String,
    /// 1-based page number (default 1).
    pub page: Option<u64>,
    /// Rows per page, 1..=100 (default 20).
    pub limit: Option<u64>,
}

/// One page of the unified needs-review list — the health page's Movies / TV
/// Shows columns (Issue 6: needs-review + fallback + missing-metadata merged
/// into one section, split by library type, real pagination). Admin only.
#[utoipa::path(
    get,
    path = "/api/v1/admin/needs-review",
    tag = "admin",
    params(
        ("type" = String, Query, description = "Column to page: `movie` or `tv`"),
        ("page" = u64, Query, description = "1-based page number (default 1)"),
        ("limit" = u64, Query, description = "Rows per page, 1..=100 (default 20)"),
    ),
    responses(
        (status = 200, description = "One needs-review page", body = NeedsReviewPageResponse),
        (status = 401, description = "Authentication required"),
        (status = 403, description = "Admin only"),
        (status = 422, description = "Invalid type / page / limit", body = ErrorBody),
    )
)]
async fn get_needs_review(
    State(state): State<crate::AppState>,
    auth: AuthUser,
    Query(q): Query<NeedsReviewQuery>,
) -> Result<Json<NeedsReviewPageResponse>, ApiError> {
    require_admin(&auth)?;
    let kind = match q.r#type.as_str() {
        "movie" => NeedsReviewKind::Movie,
        "tv" => NeedsReviewKind::Tv,
        other => {
            return Err(ApiError::UnprocessableEntity(format!(
                "needs-review type must be 'movie' or 'tv', got '{other}'"
            )));
        }
    };
    let page = q.page.unwrap_or(1);
    let limit = q
        .limit
        .unwrap_or(mariner_core::PageWindow::DEFAULT_LIMIT as u64);
    if page == 0 || !(1..=100).contains(&limit) {
        return Err(ApiError::UnprocessableEntity(
            "page must be >= 1 and limit must be between 1 and 100".to_owned(),
        ));
    }
    let page_data = state
        .system_service
        .needs_review_page(kind, page, limit)
        .await?;
    Ok(Json(NeedsReviewPageResponse::from_page(
        kind, page, limit, &page_data,
    )))
}

/// List match providers for manual resolution (admin only).
///
/// Names include enabled keyless match providers across all library types.
/// Each type defaults to its first configured match provider, or `null` if it has none.
#[utoipa::path(
    get,
    path = "/api/v1/admin/metadata/providers",
    tag = "admin",
    responses(
        (status = 200, description = "Distinct match-provider names", body = MetadataProvidersResponse),
        (status = 401, description = "Authentication required"),
        (status = 403, description = "Admin only"),
    )
)]
async fn get_metadata_providers(
    State(service): State<Option<EnrichmentService>>,
    auth: AuthUser,
) -> Result<Json<MetadataProvidersResponse>, ApiError> {
    require_admin(&auth)?;
    let (names, movie, tv, music) = match service {
        Some(service) => (
            service.provider_names(),
            service.default_provider_for(&mariner_core::LibraryType::Movie),
            service.default_provider_for(&mariner_core::LibraryType::Tv),
            service.default_provider_for(&mariner_core::LibraryType::Music),
        ),
        None => (Vec::new(), None, None, None),
    };
    Ok(Json(MetadataProvidersResponse::new(
        names,
        MetadataProviderDefaults::new(movie, tv, music),
    )))
}

/// Scheduled metadata/artwork refresh status: configured cadences, per-provider
/// totals, and the most recently updated refresh-state rows (last refreshed and
/// recent failures). Admin only.
#[utoipa::path(
    get,
    path = "/api/v1/admin/metadata/refresh/status",
    tag = "admin",
    responses(
        (status = 200, description = "Refresh status", body = MetadataRefreshStatusResponse),
        (status = 401, description = "Authentication required"),
        (status = 403, description = "Admin only"),
        (status = 503, description = "No metadata providers configured"),
    )
)]
async fn get_metadata_refresh_status(
    State(service): State<Option<EnrichmentService>>,
    auth: AuthUser,
) -> Result<Json<MetadataRefreshStatusResponse>, ApiError> {
    require_admin(&auth)?;
    let service = service.ok_or_else(|| {
        ApiError::ServiceUnavailable("no metadata providers configured on this server".to_owned())
    })?;
    let status = service
        .refresh_status()
        .await
        .map_err(|e| ApiError::from(ServiceError::from(e)))?;
    Ok(Json(MetadataRefreshStatusResponse::from_status(&status)))
}

/// Search one named provider for a media item — returns every candidate so
/// the admin can pick (the health page's manual-resolve modal). Admin only.
#[utoipa::path(
    post,
    path = "/api/v1/admin/metadata/{item_id}/search",
    request_body = ProviderSearchRequest,
    params(
        ("item_id" = String, Path, description = "Media item id"),
    ),
    responses(
        (status = 200, description = "Provider candidates", body = Vec<MetadataCandidateResponse>),
        (status = 401, description = "Authentication required"),
        (status = 403, description = "Admin only"),
        (status = 404, description = "Item or provider not found"),
        (status = 503, description = "No metadata providers configured"),
        (status = 502, description = "Upstream provider failure", body = crate::error::ErrorBody),
    ),
    tag = "admin"
)]
async fn search_metadata(
    State(service): State<Option<EnrichmentService>>,
    auth: AuthUser,
    Path(item_id): Path<String>,
    Json(req): Json<ProviderSearchRequest>,
) -> Result<Json<Vec<MetadataCandidateResponse>>, ApiError> {
    require_admin(&auth)?;
    let service = service.ok_or_else(|| {
        ApiError::ServiceUnavailable("no metadata providers configured on this server".to_owned())
    })?;
    if req.query.trim().is_empty() {
        return Err(ApiError::Model(
            mariner_core::ModelError::InvalidFieldValue {
                field_name: "query".into(),
                message: "query must not be empty".into(),
            },
        ));
    }
    // Cap the query length before it reaches the provider gateway: unbounded admin
    // input must not become an unbounded provider request or log line.
    let query = mariner_core::util::truncate_chars(&req.query, 200);
    let candidates = service
        .search_provider_for_item(ItemId::parse_str(&item_id)?, &req.provider, query)
        .await
        .map_err(|e| ApiError::from(ServiceError::from(e)))?;
    Ok(Json(
        candidates
            .iter()
            .map(MetadataCandidateResponse::from_result)
            .collect(),
    ))
}

/// Persist a provider entry (fetched by its provider id) for a media item —
/// the health page's manual-resolve confirm step. Clears `needs_review`.
/// Admin only.
#[utoipa::path(
    post,
    path = "/api/v1/admin/metadata/{item_id}/apply",
    request_body = ProviderApplyRequest,
    params(
        ("item_id" = String, Path, description = "Media item id"),
    ),
    responses(
        (status = 204, description = "Metadata applied"),
        (status = 401, description = "Authentication required"),
        (status = 403, description = "Admin only"),
        (status = 404, description = "Item or provider not found"),
        (status = 503, description = "No metadata providers configured"),
        (status = 502, description = "Upstream provider failure", body = crate::error::ErrorBody),
    ),
    tag = "admin"
)]
async fn apply_metadata(
    axum::Extension(inbound): axum::Extension<InboundComplete>,
    State(service): State<Option<EnrichmentService>>,
    auth: AuthUser,
    Path(item_id): Path<String>,
    Json(req): Json<ProviderApplyRequest>,
) -> Result<axum::http::StatusCode, ApiError> {
    require_admin(&auth)?;
    let service = service.ok_or_else(|| {
        ApiError::ServiceUnavailable("no metadata providers configured on this server".to_owned())
    })?;
    if req.provider_id.trim().is_empty() {
        return Err(ApiError::Model(
            mariner_core::ModelError::InvalidFieldValue {
                field_name: "provider_id".into(),
                message: "provider_id must not be empty".into(),
            },
        ));
    }
    if !validate_provider_id_shape(&req.provider_id) {
        return Err(ApiError::Model(
            mariner_core::ModelError::InvalidFieldValue {
                field_name: "provider_id".into(),
                message: "provider_id must be a single path-safe identifier".into(),
            },
        ));
    }
    let item_id = ItemId::parse_str(&item_id)?;
    inbound.mark();
    service
        .apply_provider_metadata(item_id, &req.provider, &req.provider_id)
        .await
        .map_err(|e| ApiError::from(ServiceError::from(e)))?;
    Ok(axum::http::StatusCode::NO_CONTENT)
}

/// Search one named provider for a whole TV show — returns every candidate so
/// the admin can pick (the health page's manual-resolve modal for an
/// unresolved show). Admin only.
#[utoipa::path(
    post,
    path = "/api/v1/admin/shows/{show_id}/metadata/search",
    request_body = ProviderSearchRequest,
    params(
        ("show_id" = String, Path, description = "TV show id"),
    ),
    responses(
        (status = 200, description = "Provider candidates", body = Vec<MetadataCandidateResponse>),
        (status = 401, description = "Authentication required"),
        (status = 403, description = "Admin only"),
        (status = 404, description = "Show or provider not found"),
        (status = 503, description = "No metadata providers configured"),
        (status = 502, description = "Upstream provider failure", body = crate::error::ErrorBody),
    ),
    tag = "admin"
)]
async fn search_show_metadata(
    State(service): State<Option<EnrichmentService>>,
    auth: AuthUser,
    Path(show_id): Path<String>,
    Json(req): Json<ProviderSearchRequest>,
) -> Result<Json<Vec<MetadataCandidateResponse>>, ApiError> {
    require_admin(&auth)?;
    let service = service.ok_or_else(|| {
        ApiError::ServiceUnavailable("no metadata providers configured on this server".to_owned())
    })?;
    if req.query.trim().is_empty() {
        return Err(ApiError::Model(
            mariner_core::ModelError::InvalidFieldValue {
                field_name: "query".into(),
                message: "query must not be empty".into(),
            },
        ));
    }
    // Cap the query length before it reaches the provider gateway.
    let query = mariner_core::util::truncate_chars(&req.query, 200);
    let candidates = service
        .search_provider_for_show(ShowId::parse_str(&show_id)?, &req.provider, query)
        .await
        .map_err(|e| ApiError::from(ServiceError::from(e)))?;
    Ok(Json(
        candidates
            .iter()
            .map(MetadataCandidateResponse::from_result)
            .collect(),
    ))
}

/// Persist a provider entry (fetched by its provider id) for a whole TV show —
/// the health page's manual-resolve confirm step for an unresolved show. Admin
/// only. Reports the show's remaining metadata gaps instead of a bare
/// 204, so the admin learns what still needs work without re-checking health.
#[utoipa::path(
    post,
    path = "/api/v1/admin/shows/{show_id}/metadata/apply",
    request_body = ProviderApplyRequest,
    params(
        ("show_id" = String, Path, description = "TV show id"),
    ),
    responses(
        (status = 200, description = "Metadata applied, with remaining gaps", body = ApplyShowMetadataResponse),
        (status = 401, description = "Authentication required"),
        (status = 403, description = "Admin only"),
        (status = 404, description = "Show or provider not found"),
        (status = 503, description = "No metadata providers configured"),
        (status = 502, description = "Upstream provider failure", body = crate::error::ErrorBody),
    ),
    tag = "admin"
)]
async fn apply_show_metadata(
    axum::Extension(inbound): axum::Extension<InboundComplete>,
    State(service): State<Option<EnrichmentService>>,
    auth: AuthUser,
    Path(show_id): Path<String>,
    Json(req): Json<ProviderApplyRequest>,
) -> Result<Json<ApplyShowMetadataResponse>, ApiError> {
    require_admin(&auth)?;
    let service = service.ok_or_else(|| {
        ApiError::ServiceUnavailable("no metadata providers configured on this server".to_owned())
    })?;
    if req.provider_id.trim().is_empty() {
        return Err(ApiError::Model(
            mariner_core::ModelError::InvalidFieldValue {
                field_name: "provider_id".into(),
                message: "provider_id must not be empty".into(),
            },
        ));
    }
    if !validate_provider_id_shape(&req.provider_id) {
        return Err(ApiError::Model(
            mariner_core::ModelError::InvalidFieldValue {
                field_name: "provider_id".into(),
                message: "provider_id must be a single path-safe identifier".into(),
            },
        ));
    }
    let show_id = ShowId::parse_str(&show_id)?;
    inbound.mark();
    let result = service
        .apply_provider_metadata_for_show(show_id, &req.provider, &req.provider_id)
        .await
        .map_err(|e| ApiError::from(ServiceError::from(e)))?;
    Ok(Json(ApplyShowMetadataResponse::from_gaps(result.remaining)))
}

#[cfg(test)]
mod tests {
    mod apply_deadline;
    use super::*;
    use crate::test_helpers::body_json;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use mariner_core::test_support::seed_user;
    use tower::util::ServiceExt;

    #[tokio::test]
    async fn admin_routes_require_admin() {
        let (state, token, _db) = crate::test_helpers::authenticated_test_state().await;
        let standard = seed_user(&_db.handle, "standard", false).await;
        let standard_token = state
            .auth_service
            .create_session(standard.id)
            .await
            .unwrap();
        let app = router().with_state(state);

        for path in ["/api/v1/admin/duplicates", "/api/v1/admin/health"] {
            let res = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(path)
                        .header("cookie", format!("mariner_session={standard_token}"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(res.status(), StatusCode::FORBIDDEN, "{path} admin-only");

            let res = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(path)
                        .header("cookie", format!("mariner_session={token}"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(res.status(), StatusCode::OK, "{path} works for admin");
        }
    }

    #[tokio::test]
    async fn duplicates_resolve_and_undo_round_trip() {
        use mariner_core::LibraryType;

        let (state, token, db) = crate::test_helpers::authenticated_test_state().await;
        let lib =
            mariner_core::test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "")
                .await;
        for path in ["/movies/dup_a.mkv", "/movies/dup_b.mkv"] {
            let item = mariner_core::test_support::seed_media_item(&db.handle, &lib.id, path).await;
            mariner_core::test_support::seed_media_metadata_with(
                &db.handle,
                &item.id,
                "Same Movie",
                mariner_core::test_support::SeedMediaMetadata {
                    provider: Some("tmdb".to_owned()),
                    provider_id: Some("603".to_owned()),
                    ..Default::default()
                },
            )
            .await;
        }

        let app = router().with_state(state);
        let cookie = format!("mariner_session={token}");

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/admin/duplicates")
                    .header("cookie", &cookie)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let body = body_json(res).await;
        assert_eq!(body.as_array().unwrap().len(), 1);
        assert_eq!(body[0]["group_key"], "identity:tmdb:603");
        assert_eq!(body[0]["reason"], "identity");

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/admin/duplicates/resolve")
                    .header("cookie", &cookie)
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"group_key":"identity:tmdb:603","action":"acknowledge"}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let resolved = body_json(res).await;
        assert_eq!(resolved["action"], "acknowledge");

        // The group no longer appears; the resolved list has it.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/admin/duplicates")
                    .header("cookie", &cookie)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert!(body_json(res).await.as_array().unwrap().is_empty());

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/admin/duplicates/resolved")
                    .header("cookie", &cookie)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(body_json(res).await.as_array().unwrap().len(), 1);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/admin/duplicates/undo")
                    .header("cookie", &cookie)
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"group_key":"identity:tmdb:603"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NO_CONTENT);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/admin/duplicates")
                    .header("cookie", &cookie)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(body_json(res).await.as_array().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn duplicates_remove_rejects_non_members_and_deletes_members() {
        use mariner_core::LibraryType;

        let (state, token, db) = crate::test_helpers::authenticated_test_state().await;
        let lib =
            mariner_core::test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "")
                .await;
        let mut ids = Vec::new();
        for (path, provider_id) in [
            ("/movies/a.mkv", "603"),
            ("/movies/b.mkv", "603"),
            ("/movies/c.mkv", "999"),
        ] {
            let item = mariner_core::test_support::seed_media_item(&db.handle, &lib.id, path).await;
            mariner_core::test_support::seed_media_metadata_with(
                &db.handle,
                &item.id,
                "Movie",
                mariner_core::test_support::SeedMediaMetadata {
                    provider: Some("tmdb".to_owned()),
                    provider_id: Some(provider_id.to_owned()),
                    ..Default::default()
                },
            )
            .await;
            ids.push(item.id);
        }
        let (a, _b, c) = (ids[0].clone(), ids[1].clone(), ids[2].clone());

        let app = router().with_state(state);
        let cookie = format!("mariner_session={token}");

        let post = |body: String| {
            Request::builder()
                .method("POST")
                .uri("/api/v1/admin/duplicates/resolve")
                .header("cookie", cookie.clone())
                .header("content-type", "application/json")
                .body(Body::from(body))
                .unwrap()
        };

        // A non-member id is rejected before anything is deleted.
        let res = app
            .clone()
            .oneshot(post(format!(
                r#"{{"group_key":"identity:tmdb:603","action":"remove","item_ids":["{c}"]}}"#
            )))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert!(
            mariner_core::models::media_item::find_by_id(&db.pool, a.clone())
                .await
                .is_ok()
        );

        let res = app
            .clone()
            .oneshot(post(
                r#"{"group_key":"identity:tmdb:603","action":"remove","item_ids":[]}"#.to_owned(),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);

        let res = app
            .clone()
            .oneshot(post(format!(
                r#"{{"group_key":"identity:tmdb:603","action":"remove","item_ids":["{a}"]}}"#
            )))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert!(
            mariner_core::models::media_item::find_by_id(&db.pool, a.clone())
                .await
                .is_err(),
            "the member's DB row is gone"
        );

        // The resolution was persisted in the same savepoint, so the group is gone.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/admin/duplicates")
                    .header("cookie", cookie.clone())
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert!(
            body_json(res)
                .await
                .as_array()
                .unwrap()
                .iter()
                .all(|group| group["group_key"] != "identity:tmdb:603")
        );

        // A removal cannot be undone server-side.
        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/admin/duplicates/undo")
                    .header("cookie", format!("mariner_session={token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"group_key":"identity:tmdb:603"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    }

    #[tokio::test]
    async fn new_duplicate_routes_require_admin() {
        let (state, token, db) = crate::test_helpers::authenticated_test_state().await;
        let standard = seed_user(&db.handle, "standard", false).await;
        let standard_token = state
            .auth_service
            .create_session(standard.id)
            .await
            .unwrap();
        let app = router().with_state(state);

        for (method, path, body) in [
            ("GET", "/api/v1/admin/duplicates/resolved", "{}"),
            (
                "POST",
                "/api/v1/admin/duplicates/resolve",
                r#"{"group_key":"x","action":"acknowledge","item_ids":[]}"#,
            ),
            (
                "POST",
                "/api/v1/admin/duplicates/undo",
                r#"{"group_key":"x"}"#,
            ),
        ] {
            let res = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method(method)
                        .uri(path)
                        .header("cookie", format!("mariner_session={standard_token}"))
                        .header("content-type", "application/json")
                        .body(Body::from(body))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(res.status(), StatusCode::FORBIDDEN, "{path} admin-only");
        }
        let _ = token;
    }

    #[tokio::test]
    async fn health_reports_ok_summary_on_clean_library() {
        let (state, token, _db) = crate::test_helpers::authenticated_test_state().await;
        let app = router().with_state(state);
        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/admin/health")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["summary"], "ok");
        assert_eq!(body["missing"]["count"], 0);
        assert_eq!(body["needs_review"]["items"]["count"], 0);
        assert_eq!(body["needs_review"]["shows"]["count"], 0);
        assert_eq!(body["fallback"]["items"]["count"], 0);
        assert_eq!(body["fallback"]["shows"]["count"], 0);
        assert!(body["checked_at"].as_i64().is_some());
    }

    #[tokio::test]
    async fn health_missing_metadata_has_no_seasons_bucket_and_rolls_shows_up() {
        use mariner_core::LibraryType;
        use mariner_core::NewTvSeason;
        use mariner_core::NewTvShow;

        let db = mariner_core::test_support::test_db().await;
        let handle = db.handle.clone();
        let tv_lib =
            mariner_core::test_support::seed_library(&handle, "TV", LibraryType::Tv, "").await;
        let t = mariner_core::test_support::now_secs();
        let show = mariner_core::test_support::insert_tv_show(
            &handle,
            &NewTvShow {
                library_id: tv_lib.id.clone(),
                title: "Incomplete Show".to_owned(),
                provider_id: None,
                provider: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert show");
        // A season with no `name` rolls up to its show — TV is managed at show level.
        mariner_core::test_support::insert_tv_season(
            &handle,
            &NewTvSeason {
                show_id: show.id.clone(),
                season_number: 1,
                provider_id: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert season");

        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
        let admin = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .unwrap();
        let token = state.auth_service.create_session(admin.id).await.unwrap();
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/admin/health")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;

        assert!(
            body["missing_metadata"].get("seasons").is_none(),
            "health response must not include a seasons bucket"
        );
        assert_eq!(body["missing_metadata"]["shows"]["count"], 1);
        assert_eq!(
            body["missing_metadata"]["shows"]["items"][0]["title"],
            "Incomplete Show"
        );
    }

    #[tokio::test]
    async fn health_needs_review_and_fallback_shows_roll_up_episodes_into_one_show() {
        use mariner_core::LibraryType;
        use mariner_core::NewTvSeason;
        use mariner_core::NewTvShow;
        use mariner_core::write_actor::{SqlValue, TableName, WritePriority};

        let db = mariner_core::test_support::test_db().await;
        let handle = db.handle.clone();
        let tv_lib =
            mariner_core::test_support::seed_library(&handle, "TV", LibraryType::Tv, "").await;
        let t = mariner_core::test_support::now_secs();

        let show = mariner_core::test_support::insert_tv_show(
            &handle,
            &NewTvShow {
                library_id: tv_lib.id.clone(),
                title: "Review Show".to_owned(),
                provider_id: None,
                provider: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert show");
        let season = mariner_core::test_support::insert_tv_season(
            &handle,
            &NewTvSeason {
                show_id: show.id.clone(),
                season_number: 1,
                provider_id: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert season");

        // Two plain fallback episodes plus one needs_review episode; the buckets
        // are mutually exclusive, so each flags the show once.
        for i in 0..3 {
            let ep = mariner_core::models::media_item::insert(
                &handle,
                &mariner_core::NewMediaItem::builder()
                    .library_id(tv_lib.id.clone())
                    .path(format!("/tv/review/s01e{:02}.mkv", i + 1))
                    .size(1_000_000)
                    .mtime(t)
                    .season_id(Some(season.id.clone()))
                    .episode_number(Some(i as i64 + 1))
                    .created_at(t)
                    .updated_at(t)
                    .build()
                    .expect("valid NewMediaItem"),
            )
            .await
            .expect("insert episode");
            mariner_core::test_support::seed_media_metadata(
                &handle,
                &ep.id,
                &format!("Review S1E{}", i + 1),
            )
            .await;
            if i < 2 {
                db.handle
                    .update(
                        WritePriority::Low,
                        TableName::MediaMetadata,
                        vec!["provider"],
                        vec![SqlValue::text("fallback")],
                        vec!["media_item_id"],
                        vec![SqlValue::text(ep.id.to_string())],
                    )
                    .await
                    .expect("mark episode fallback");
            } else {
                db.handle
                    .update(
                        WritePriority::Low,
                        TableName::MediaMetadata,
                        vec!["needs_review"],
                        vec![SqlValue::integer(1)],
                        vec!["media_item_id"],
                        vec![SqlValue::text(ep.id.to_string())],
                    )
                    .await
                    .expect("flag episode needs_review");
            }
        }

        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
        let admin = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .unwrap();
        let token = state.auth_service.create_session(admin.id).await.unwrap();
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/admin/health")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;

        // 3 flagged episodes roll into exactly one show row per bucket; the
        // review-flagged episode is not double-counted in fallback.
        assert_eq!(
            body["needs_review"]["shows"]["count"], 1,
            "all needs-review episodes roll into one show"
        );
        assert_eq!(
            body["needs_review"]["shows"]["items"][0]["title"],
            "Review Show"
        );

        assert_eq!(
            body["fallback"]["shows"]["count"], 1,
            "fallback episodes roll into one show; review-flagged is excluded"
        );
        assert_eq!(
            body["fallback"]["shows"]["items"][0]["title"],
            "Review Show"
        );

        // No episode surfaces in the media-items subgroups.
        assert_eq!(body["needs_review"]["items"]["count"], 0);
        assert_eq!(body["fallback"]["items"]["count"], 0);
    }

    #[tokio::test]
    async fn health_reports_fallback_bucket_for_filename_title_items() {
        use mariner_core::LibraryType;
        use mariner_core::write_actor::{SqlValue, TableName, WritePriority};
        let db = mariner_core::test_support::test_db().await;
        let lib = mariner_core::test_support::seed_library(
            &db.handle,
            "Movies",
            LibraryType::Movie,
            "/media/movies",
        )
        .await;
        let item = mariner_core::test_support::seed_media_item(
            &db.handle,
            &lib.id,
            "/media/movies/stuck.mkv",
        )
        .await;
        // Write the fallback row through the WriteActor — never a raw INSERT here.
        mariner_core::test_support::seed_media_metadata(&db.handle, &item.id, "Stuck (2010)").await;
        db.handle
            .update(
                WritePriority::Low,
                TableName::MediaMetadata,
                vec!["provider"],
                vec![SqlValue::text("fallback")],
                vec!["media_item_id"],
                vec![SqlValue::text(item.id.to_string())],
            )
            .await
            .expect("mark fallback provider");

        let unmatched = mariner_core::test_support::seed_media_item(
            &db.handle,
            &lib.id,
            "/media/movies/new.mkv",
        )
        .await;
        mariner_core::test_support::seed_media_metadata(&db.handle, &unmatched.id, "New").await;

        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
        let admin = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .unwrap();
        let token = state.auth_service.create_session(admin.id).await.unwrap();
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/admin/health")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["fallback"]["items"]["count"], 1);
        assert_eq!(
            body["unmatched"]["items"]["count"], 2,
            "both the provider-less item and the fallback item lack a provider and artwork"
        );
        let unmatched_ids: Vec<&str> = body["unmatched"]["items"]["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|row| row["id"].as_str())
            .collect();
        assert!(unmatched_ids.contains(&unmatched.id.to_string().as_str()));
        assert!(unmatched_ids.contains(&item.id.to_string().as_str()));
        assert_eq!(
            body["fallback"]["items"]["items"][0]["title"], "Stuck (2010)",
            "the fallback row is surfaced with its filename title"
        );
        assert_eq!(body["fallback"]["shows"]["count"], 0);
        assert_eq!(
            body["summary"], "attention",
            "fallback items keep the page in attention"
        );
    }

    #[tokio::test]
    async fn health_counts_report_true_totals_beyond_the_fifty_item_cap() {
        use mariner_core::LibraryType;
        let db = mariner_core::test_support::test_db().await;
        let lib = mariner_core::test_support::seed_library(
            &db.handle,
            "Movies",
            LibraryType::Movie,
            "/media/movies",
        )
        .await;
        let now = mariner_core::test_support::now_secs();
        for i in 0..60 {
            let item = mariner_core::test_support::seed_media_item(
                &db.handle,
                &lib.id,
                &format!("/media/movies/gone-{i}.mkv"),
            )
            .await;
            mariner_core::models::media_item::mark_missing(&db.pool, &db.handle, item.id, now)
                .await
                .expect("mark missing");
        }

        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
        let admin = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .unwrap();
        let token = state.auth_service.create_session(admin.id).await.unwrap();
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/admin/health")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(
            body["missing"]["count"], 60,
            "count is the true total, not the capped item list"
        );
        assert_eq!(
            body["missing"]["items"].as_array().unwrap().len(),
            50,
            "items stay capped at 50"
        );
        assert_eq!(body["summary"], "attention");
    }

    #[tokio::test]
    async fn health_flags_matched_movie_missing_poster() {
        use mariner_core::LibraryType;
        let db = mariner_core::test_support::test_db().await;
        let lib = mariner_core::test_support::seed_library(
            &db.handle,
            "Movies",
            LibraryType::Movie,
            "/media/movies",
        )
        .await;
        let item = mariner_core::test_support::seed_media_item(
            &db.handle,
            &lib.id,
            "/media/movies/The Deal.mp4",
        )
        .await;
        mariner_core::test_support::seed_media_metadata_with(
            &db.handle,
            &item.id,
            "The Deal",
            mariner_core::test_support::SeedMediaMetadata {
                provider: Some("tmdb".to_owned()),
                ..Default::default()
            },
        )
        .await;

        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
        let admin = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .unwrap();
        let token = state.auth_service.create_session(admin.id).await.unwrap();
        let app = router().with_state(state);
        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/admin/health")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["missing_metadata"]["items"]["count"], 1);
        assert_eq!(
            body["missing_metadata"]["items"]["items"][0]["title"],
            "The Deal"
        );
        assert_eq!(body["summary"], "attention");
    }

    #[tokio::test]
    async fn health_unmatched_bucket_reports_true_total_and_attention() {
        use mariner_core::LibraryType;
        let db = mariner_core::test_support::test_db().await;
        let lib = mariner_core::test_support::seed_library(
            &db.handle,
            "Movies",
            LibraryType::Movie,
            "/media/movies",
        )
        .await;
        for i in 0..60 {
            let item = mariner_core::test_support::seed_media_item(
                &db.handle,
                &lib.id,
                &format!("/media/movies/unmatched-{i}.mkv"),
            )
            .await;
            mariner_core::test_support::seed_media_metadata(
                &db.handle,
                &item.id,
                &format!("Unmatched {i}"),
            )
            .await;
        }

        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
        let admin = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .unwrap();
        let token = state.auth_service.create_session(admin.id).await.unwrap();
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/admin/health")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(
            body["unmatched"]["items"]["count"], 60,
            "unmatched count is the true total, not the capped item list"
        );
        assert_eq!(
            body["unmatched"]["items"]["items"]
                .as_array()
                .unwrap()
                .len(),
            50,
            "unmatched preview stays capped at 50"
        );
        assert_eq!(body["fallback"]["items"]["count"], 0);
        assert_eq!(body["needs_review"]["items"]["count"], 0);
        assert_eq!(body["missing_metadata"]["items"]["count"], 0);
        assert_eq!(body["missing"]["count"], 0);
        assert_eq!(
            body["summary"], "attention",
            "unmatched rows alone must keep the report in attention"
        );
    }

    #[tokio::test]
    async fn metadata_providers_reports_defaults_for_movie_and_tv() {
        use mariner_core::Gateway;
        use mariner_core::LibraryType;
        use mariner_core::StubProvider;
        use mariner_core::services::EnrichmentService;
        use std::sync::Arc;

        let db = mariner_core::test_support::test_db().await;
        // The defaults map must carry the FIRST configured provider per type.
        let stub = Arc::new(StubProvider::new());
        let gateway = Gateway::new()
            .with_match_providers(LibraryType::Movie, vec![stub.clone()])
            .with_match_providers(LibraryType::Tv, vec![stub.clone(), stub.clone()]);
        let enrichment = EnrichmentService::new(
            db.pool.clone(),
            gateway,
            mariner_core::events::EventBus::new(),
            db.handle.clone(),
        );
        let state = crate::AppState::new(db.pool.clone(), None)
            .with_write_actor_all(&db.handle)
            .with_enrichment(enrichment);
        let admin = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .unwrap();
        let token = state.auth_service.create_session(admin.id).await.unwrap();
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/admin/metadata/providers")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["names"].as_array().unwrap().len(), 1);
        assert_eq!(body["names"][0], "stub");
        assert_eq!(body["defaults"]["movie"], "stub");
        assert_eq!(body["defaults"]["tv"], "stub");
    }

    #[tokio::test]
    async fn metadata_providers_defaults_are_null_without_enrichment() {
        let (state, token, _db) = crate::test_helpers::authenticated_test_state().await;
        let app = router().with_state(state);
        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/admin/metadata/providers")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["names"].as_array().unwrap().len(), 0);
        assert!(body["defaults"]["movie"].is_null());
        assert!(body["defaults"]["tv"].is_null());
    }

    #[tokio::test]
    async fn show_metadata_search_and_apply_handlers_work() {
        use mariner_core::Gateway;
        use mariner_core::LibraryType;
        use mariner_core::NewTvShow;
        use mariner_core::StubProvider;
        use mariner_core::services::EnrichmentService;
        use std::sync::Arc;

        let db = mariner_core::test_support::test_db().await;
        let tv_lib =
            mariner_core::test_support::seed_library(&db.handle, "TV", LibraryType::Tv, "").await;
        let t = mariner_core::test_support::now_secs();
        let show = mariner_core::test_support::insert_tv_show(
            &db.handle,
            &NewTvShow {
                library_id: tv_lib.id.clone(),
                title: "Full Test Show".to_owned(),
                provider_id: None,
                provider: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert show");

        let stub = Arc::new(StubProvider::new());
        let gateway = Gateway::new()
            .with_match_providers(LibraryType::Tv, vec![stub.clone()])
            .with_match_providers(LibraryType::Movie, vec![stub]);
        let movies =
            mariner_core::test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "")
                .await;
        let movie = mariner_core::test_support::seed_media_item(
            &db.handle,
            &movies.id,
            "/movies/Example.mkv",
        )
        .await;
        let (writer, handle) = mariner_core::write_actor::WriteActor::new(&db.db_path())
            .await
            .unwrap();
        let enrichment = EnrichmentService::new(
            db.pool.clone(),
            gateway,
            mariner_core::events::EventBus::new(),
            handle.clone(),
        );
        let state = crate::AppState::new(db.pool.clone(), None)
            .with_write_actor_all(&db.handle)
            .with_enrichment(enrichment);
        let admin = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .unwrap();
        let token = state.auth_service.create_session(admin.id).await.unwrap();
        let app = crate::routes::router().with_state(state);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1/admin/shows/{}/metadata/search", show.id))
                    .header("cookie", format!("mariner_session={token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        "{\"provider\":\"stub\",\"query\":\"Full Test Show\"}".to_owned(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert!(
            !body.as_array().unwrap().is_empty(),
            "search should return at least one candidate"
        );

        let apply = |uri: String, body| {
            app.clone().oneshot(
                Request::builder()
                    .method("POST")
                    .uri(uri)
                    .header("cookie", format!("mariner_session={token}"))
                    .header("content-type", "application/json")
                    .body(body)
                    .unwrap(),
            )
        };
        let item_uri = format!("/api/v1/admin/metadata/{}/apply", movie.id);
        let show_uri = format!("/api/v1/admin/shows/{}/metadata/apply", show.id);
        // A stalled body is still subject to the normal inbound deadline.
        let (started, waiting) = tokio::sync::oneshot::channel();
        let stalled = Body::from_stream(futures::stream::once(async move {
            started.send(()).unwrap();
            std::future::pending::<Result<String, std::io::Error>>().await
        }));
        let pending = apply(item_uri.clone(), stalled);
        tokio::pin!(pending);
        tokio::select! {
            _ = waiting => {},
            response = &mut pending => panic!("early response: {response:?}"),
        }
        tokio::time::pause();
        tokio::time::advance(crate::routes::NON_STREAMING_REQUEST_TIMEOUT).await;
        assert_eq!(pending.await.unwrap().status(), StatusCode::REQUEST_TIMEOUT);
        tokio::time::resume();
        assert_eq!(handle.queued_low_writes(), 0);
        // Consume almost all the inbound budget before preparation begins.
        let (ready, reading) = tokio::sync::oneshot::channel();
        let (release, delayed) = tokio::sync::oneshot::channel();
        let item = apply(
            item_uri,
            Body::from_stream(futures::stream::once(async move {
                ready.send(()).unwrap();
                delayed.await.unwrap();
                Ok::<_, std::io::Error>(r#"{"provider":"stub","provider_id":"stub-movie-full"}"#)
            })),
        );
        let series = apply(
            show_uri,
            Body::from(r#"{"provider":"stub","provider_id":"stub-tv-full"}"#),
        );
        tokio::pin!(item, series);
        tokio::select! {
            _ = reading => {},
            response = &mut item => panic!("early response: {response:?}"),
        }
        tokio::time::pause();
        tokio::time::advance(
            crate::routes::NON_STREAMING_REQUEST_TIMEOUT - std::time::Duration::from_secs(1),
        )
        .await;
        tokio::time::resume();
        release.send(()).unwrap();
        tokio::select! {
            response = &mut item => panic!("item returned before commit: {response:?}"),
            response = &mut series => panic!("show returned before commit: {response:?}"),
            () = async { while handle.queued_low_writes() < 2 { tokio::task::yield_now().await; } } => {}
        }
        tokio::time::pause();
        // Both admitted commands must survive even the preparation deadline.
        tokio::time::advance(std::time::Duration::from_secs(121)).await;
        assert!(futures::poll!(&mut item).is_pending());
        assert!(futures::poll!(&mut series).is_pending());
        tokio::time::resume();
        let worker = writer.spawn();
        assert_eq!(item.await.unwrap().status(), StatusCode::NO_CONTENT);
        let res = series.await.unwrap();
        handle.shutdown();
        worker.await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["applied"], true, "apply response confirms success");
        assert_eq!(
            body["remaining"]["incomplete_episodes"], 0,
            "the bare test show has no episodes to leave unmatched"
        );
        assert_eq!(
            body["remaining"]["episodes"].as_array().map(Vec::len),
            Some(0)
        );

        let updated = mariner_core::models::tv_show::find_by_id(&db.pool, show.id)
            .await
            .expect("find show");
        assert_eq!(updated.provider.as_deref(), Some("stub"));
        assert_eq!(updated.provider_id.as_deref(), Some("stub-tv-full"));
    }

    #[tokio::test]
    async fn generate_trickplay_requires_admin() {
        let (state, token, _db) = crate::test_helpers::authenticated_test_state().await;
        let standard = seed_user(&_db.handle, "standard", false).await;
        let standard_token = state
            .auth_service
            .create_session(standard.id)
            .await
            .unwrap();
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/admin/trickplay/generate")
                    .header("cookie", format!("mariner_session={standard_token}"))
                    .header("content-type", "application/json")
                    .body(Body::from("{}".to_owned()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
        let _ = token;
    }

    #[tokio::test]
    async fn generate_trickplay_reports_503_when_not_configured() {
        let (state, token, _db) = crate::test_helpers::authenticated_test_state().await;
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/admin/trickplay/generate")
                    .header("cookie", format!("mariner_session={token}"))
                    .header("content-type", "application/json")
                    .body(Body::from("{}".to_owned()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::SERVICE_UNAVAILABLE);
    }

    #[tokio::test]
    async fn generate_trickplay_enqueues_probed_items_missing_sprites() {
        use mariner_core::LibraryType;
        use mariner_core::ProbedTechnicalInfo;
        use mariner_core::TrickplayRunner;

        let db = mariner_core::test_support::test_db().await;
        let lib =
            mariner_core::test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "")
                .await;
        let item =
            mariner_core::test_support::seed_media_item(&db.handle, &lib.id, "/movies/a.mkv").await;
        mariner_core::models::technical_info::store_probe_result(
            &db.pool,
            &db.handle,
            item.id.clone(),
            &ProbedTechnicalInfo {
                container: Some("mkv".into()),
                video_codec: Some("h264".into()),
                audio_codec: Some("aac".into()),
                resolution_width: Some(1920),
                resolution_height: Some(1080),
                duration_seconds: Some(600.0),
                ..ProbedTechnicalInfo::default()
            },
        )
        .await
        .expect("store probe result");

        // The pass only enqueues; generation happens on the worker pool.
        struct NoopRunner;
        #[async_trait::async_trait]
        impl TrickplayRunner for NoopRunner {
            async fn generate_sprite(
                &self,
                _input: &std::path::Path,
                _output: &std::path::Path,
                _tile_rows: u32,
            ) -> Result<bool, mariner_core::TrickplayError> {
                Ok(false)
            }
            fn uses_hwaccel(&self) -> bool {
                false
            }
        }
        let cache = tempfile::TempDir::new().expect("tempdir");
        let svc = mariner_core::services::TrickplayService::new(
            db.pool.clone(),
            std::sync::Arc::new(NoopRunner),
            cache.path().to_path_buf(),
            10,
            320,
            180,
            10,
            1,
            mariner_core::events::EventBus::new(),
        );
        let (state, token, _db) = crate::test_helpers::authenticated_test_state().await;
        let queue = mariner_core::test_support::start_test_queue_with_kinds(
            &db,
            &[mariner_core::services::TRICKPLAY_JOB_KIND],
        )
        .await;
        let state = state.with_trickplay(svc.with_queue(queue));
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/admin/trickplay/generate")
                    .header("cookie", format!("mariner_session={token}"))
                    .header("content-type", "application/json")
                    .body(Body::from("{}".to_owned()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["total_pending"], 1);
        assert_eq!(body["enqueued"], 1);
        assert_eq!(body["dropped"], 0);
    }

    #[tokio::test]
    async fn needs_review_pages_split_by_type_with_extras_rollup_and_pagination() {
        use mariner_core::LibraryType;
        use mariner_core::NewTvShow;
        use mariner_core::write_actor::{SqlValue, TableName, WritePriority};

        let db = mariner_core::test_support::test_db().await;
        let handle = db.handle.clone();
        let movies = mariner_core::test_support::seed_library(
            &handle,
            "Movies",
            LibraryType::Movie,
            "/media/movies",
        )
        .await;
        let tv =
            mariner_core::test_support::seed_library(&handle, "TV", LibraryType::Tv, "/media/tv")
                .await;

        // Movie items across the three buckets (needs-review, fallback-only, no
        // row); a fourth with real metadata must stay out.
        let ambiguous = mariner_core::test_support::seed_media_item(
            &handle,
            &movies.id,
            "/media/movies/Ambiguous.mkv",
        )
        .await;
        mariner_core::test_support::seed_media_metadata(&handle, &ambiguous.id, "Ambiguous").await;
        handle
            .update(
                WritePriority::Low,
                TableName::MediaMetadata,
                vec!["provider", "needs_review"],
                vec![SqlValue::text("fallback"), SqlValue::integer(1)],
                vec!["media_item_id"],
                vec![SqlValue::text(ambiguous.id.to_string())],
            )
            .await
            .expect("flag ambiguous");

        let fallback = mariner_core::test_support::seed_media_item(
            &handle,
            &movies.id,
            "/media/movies/Fallback.mkv",
        )
        .await;
        mariner_core::test_support::seed_media_metadata(&handle, &fallback.id, "Fallback").await;
        handle
            .update(
                WritePriority::Low,
                TableName::MediaMetadata,
                vec!["provider"],
                vec![SqlValue::text("fallback")],
                vec!["media_item_id"],
                vec![SqlValue::text(fallback.id.to_string())],
            )
            .await
            .expect("mark fallback");

        let unenriched = mariner_core::test_support::seed_media_item(
            &handle,
            &movies.id,
            "/media/movies/Unenriched.mkv",
        )
        .await;
        let healthy = mariner_core::test_support::seed_media_item(
            &handle,
            &movies.id,
            "/media/movies/Healthy.mkv",
        )
        .await;
        mariner_core::test_support::seed_media_metadata(&handle, &healthy.id, "Healthy").await;
        // A matched movie needs artwork too — a poster-less match is a health gap.
        handle
            .update(
                WritePriority::Low,
                TableName::MediaMetadata,
                vec!["provider", "poster_url"],
                vec![
                    SqlValue::text("tmdb"),
                    SqlValue::text("https://example.com/healthy.jpg"),
                ],
                vec!["media_item_id"],
                vec![SqlValue::text(healthy.id.to_string())],
            )
            .await
            .expect("poster healthy movie");

        // TV: one flagged show, one healthy show, and two standalone extras — one
        // under the show's folder, one under a folder matching no show (orphan).
        let t = mariner_core::test_support::now_secs();
        mariner_core::test_support::insert_tv_show(
            &handle,
            &NewTvShow {
                library_id: tv.id.clone(),
                title: "Example Title".to_owned(),
                provider_id: None,
                provider: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert example title");
        let healthy_show = mariner_core::test_support::insert_tv_show(
            &handle,
            &NewTvShow {
                library_id: tv.id.clone(),
                title: "Healthy Show".to_owned(),
                provider_id: None,
                provider: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert healthy show");
        handle
            .update(
                WritePriority::Low,
                TableName::TvShows,
                vec!["poster_url"],
                vec![SqlValue::text("http://example/poster.jpg")],
                vec!["id"],
                vec![SqlValue::text(healthy_show.id.to_string())],
            )
            .await
            .expect("poster healthy show");

        for (path, title) in [
            (
                "/media/tv/Example Title (1999)/DVD Extras/title36.mkv",
                "title36",
            ),
            ("/media/tv/Random One-off/oneoff.mkv", "oneoff"),
        ] {
            let extra = mariner_core::test_support::seed_media_item(&handle, &tv.id, path).await;
            mariner_core::test_support::seed_media_metadata(&handle, &extra.id, title).await;
            handle
                .update(
                    WritePriority::Low,
                    TableName::MediaMetadata,
                    vec!["provider"],
                    vec![SqlValue::text("fallback")],
                    vec!["media_item_id"],
                    vec![SqlValue::text(extra.id.to_string())],
                )
                .await
                .expect("mark extra fallback");
        }

        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&handle);
        let admin = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .unwrap();
        let token = state.auth_service.create_session(admin.id).await.unwrap();
        let app = router().with_state(state);

        let page1 = {
            let res = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri("/api/v1/admin/needs-review?type=movie&page=1&limit=2")
                        .header("cookie", format!("mariner_session={token}"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(res.status(), StatusCode::OK);
            body_json(res).await
        };
        assert_eq!(page1["type"], "movie");
        assert_eq!(page1["total"], 3);
        assert_eq!(page1["page"], 1);
        assert_eq!(page1["limit"], 2);
        assert_eq!(page1["items"].as_array().unwrap().len(), 2);
        let page2 = {
            let res = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri("/api/v1/admin/needs-review?type=movie&page=2&limit=2")
                        .header("cookie", format!("mariner_session={token}"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(res.status(), StatusCode::OK);
            body_json(res).await
        };
        assert_eq!(page2["total"], 3);
        assert_eq!(page2["items"].as_array().unwrap().len(), 1);

        let mut seen_ids: Vec<&str> = page1["items"]
            .as_array()
            .unwrap()
            .iter()
            .chain(page2["items"].as_array().unwrap().iter())
            .map(|i| i["id"].as_str().unwrap())
            .collect();
        seen_ids.sort_unstable();
        let mut expected = [
            ambiguous.id.to_string(),
            fallback.id.to_string(),
            unenriched.id.to_string(),
        ];
        expected.sort_unstable();
        assert_eq!(
            seen_ids,
            expected.iter().map(String::as_str).collect::<Vec<_>>(),
            "every flagged movie appears exactly once across the pages"
        );
        assert!(
            !seen_ids.contains(&healthy.id.to_string().as_str()),
            "a real metadata row keeps the item out of needs-review"
        );
        let buckets: Vec<&str> = page1["items"]
            .as_array()
            .unwrap()
            .iter()
            .chain(page2["items"].as_array().unwrap().iter())
            .map(|i| i["bucket"].as_str().unwrap())
            .collect();
        assert!(buckets.contains(&"needs_review"));
        assert!(buckets.contains(&"fallback"));
        assert!(buckets.contains(&"missing"));

        // TV: the flagged show rolls up, extras attribute to its folder, the rest orphan.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/admin/needs-review?type=tv&page=1")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let tv_page = body_json(res).await;
        assert_eq!(tv_page["type"], "tv");
        assert_eq!(tv_page["total"], 1, "only the poster-less show is flagged");
        assert_eq!(tv_page["orphan_extras"], 1);
        let shows = tv_page["shows"].as_array().unwrap();
        assert_eq!(shows.len(), 1);
        assert_eq!(shows[0]["title"], "Example Title");
        assert_eq!(
            shows[0]["unassigned_extras"], 1,
            "the Example Title-folder extra is a badge on the show row"
        );
        assert_eq!(
            shows[0]["reason"], "missing poster",
            "the flagged show's reason line is folded"
        );

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/admin/needs-review?type=music")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    }
}
