//! Media-request routes.
//!
//! Users search configured metadata providers, preview a candidate, and
//! submit a request. When providers are unavailable, the manual fallback
//! accepts a title + description. Admins get an inbox and resolve pending
//! requests as added/declined/exists.

use crate::error::ApiError;
use crate::middleware::{require_admin, AuthUser};
use crate::routes::dto::{
    AdminMediaRequestListResponse, AdminMediaRequestResponse, CreateManualMediaRequestRequest,
    CreateMediaRequestRequest, MediaRequestCandidateResponse, MediaRequestListResponse,
    MediaRequestResponse, PendingRequestCountResponse, ResolveMediaRequestRequest,
};
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use mariner_core::services::{
    EnrichmentError, EnrichmentService, MediaRequestService, ServiceError, DEFAULT_PAGE_SIZE,
    MAX_PAGE_SIZE,
};
use mariner_core::{
    GatewayError, LibraryType, MediaRequestId, ProviderMediaType, RequestMediaType, RequestStatus,
};
use serde::Deserialize;
use std::str::FromStr;

// Used in #[utoipa::path] — not referenced in non-macro Rust code.
#[allow(unused_imports)]
use crate::error::ErrorBody;

/// Routes for `/api/v1/requests` and `/api/v1/admin/requests`.
pub fn router() -> Router<crate::AppState> {
    Router::new()
        .route("/api/v1/requests", get(list_own).post(create_provider))
        .route("/api/v1/requests/search", get(search))
        .route("/api/v1/requests/manual", post(create_manual))
        .route("/api/v1/requests/:id", delete(withdraw))
        .route("/api/v1/admin/requests", get(list_admin))
        .route("/api/v1/admin/requests/pending-count", get(pending_count))
        .route("/api/v1/admin/requests/:id/resolve", post(resolve))
}

#[derive(Debug, Deserialize)]
pub struct RequestPageQuery {
    /// 0-based page number (default 0).
    pub page: Option<i64>,
    /// Page size (default 20, max 100).
    pub per_page: Option<i64>,
}

impl RequestPageQuery {
    fn page_and_size(&self) -> (i64, i64) {
        let page = self.page.unwrap_or(0).max(0);
        let per_page = self
            .per_page
            .unwrap_or(DEFAULT_PAGE_SIZE)
            .clamp(1, MAX_PAGE_SIZE);
        (page, per_page)
    }
}

#[derive(Debug, Deserialize)]
pub struct AdminRequestQuery {
    pub status: Option<String>,
    pub page: Option<i64>,
    pub per_page: Option<i64>,
}

#[derive(Debug, Deserialize)]
pub struct SearchRequestsQuery {
    pub query: String,
    /// `movie`, `tv`, or omitted to search both types in one request.
    #[serde(default)]
    pub media_type: Option<String>,
}

/// Search every configured match provider for movies and/or TV shows.
#[utoipa::path(
    get,
    path = "/api/v1/requests/search",
    tag = "requests",
    params(
        ("query" = String, Query, description = "Free-text title search"),
        (
            "media_type" = Option<String>,
            Query,
            description = "movie, tv, or omit to search both"
        ),
    ),
    responses(
        (status = 200, description = "Provider candidates", body = Vec<MediaRequestCandidateResponse>),
        (status = 401, description = "Authentication required", body = ErrorBody),
        (status = 422, description = "Invalid query or media type", body = ErrorBody),
        (status = 429, description = "Provider rate limit", body = ErrorBody),
        (status = 502, description = "Provider failure", body = ErrorBody),
        (status = 503, description = "No metadata providers configured", body = ErrorBody),
    )
)]
async fn search(
    State(state): State<crate::AppState>,
    State(enrichment): State<Option<EnrichmentService>>,
    auth: AuthUser,
    Query(query): Query<SearchRequestsQuery>,
) -> Result<Json<Vec<MediaRequestCandidateResponse>>, ApiError> {
    let enrichment = enrichment.ok_or_else(provider_unavailable)?;
    let library_types = parse_search_types(query.media_type.as_deref())?;
    let query_text = validate_query(&query.query)?;

    // The two type searches are independent provider calls — run them
    // concurrently so "all" is not slower than one type.
    let searches = library_types
        .iter()
        .map(|library_type| enrichment.search_candidates(&query_text, *library_type));
    let results = futures::future::join_all(searches).await;

    let mut candidates = Vec::new();
    let mut no_provider = 0usize;
    let mut last_error: Option<EnrichmentError> = None;
    for outcome in results {
        match outcome {
            Ok(mut hits) => candidates.append(&mut hits),
            Err(EnrichmentError::Gateway(GatewayError::NoMatchProvider(_))) => no_provider += 1,
            Err(error) => last_error = Some(error),
        }
    }
    if candidates.is_empty() {
        if let Some(error) = last_error {
            return Err(provider_error(error));
        }
        // No provider answered for any requested type: the provider path is
        // disabled, so the client must offer the manual fallback.
        if no_provider == library_types.len() {
            return Err(provider_unavailable());
        }
    }

    let viewer = auth.viewer(&state.library_service).await?;
    let mut in_library = std::collections::HashSet::new();
    for media_type in [RequestMediaType::Movie, RequestMediaType::Tv] {
        let keys: Vec<(String, String)> = candidates
            .iter()
            .filter(|candidate| request_media_type(&candidate.media_type) == Some(media_type))
            .map(|candidate| (candidate.provider.clone(), candidate.provider_id.clone()))
            .collect();
        if keys.is_empty() {
            continue;
        }
        in_library.extend(
            state
                .request_service
                .existing_library_keys(media_type, &keys, &viewer)
                .await?,
        );
    }

    Ok(Json(
        candidates
            .iter()
            .map(|candidate| {
                let exists = in_library
                    .contains(&(candidate.provider.clone(), candidate.provider_id.clone()));
                MediaRequestCandidateResponse::from_candidate(candidate, exists)
            })
            .collect(),
    ))
}

/// Create a request from a selected provider candidate.
#[utoipa::path(
    post,
    path = "/api/v1/requests",
    tag = "requests",
    request_body = CreateMediaRequestRequest,
    responses(
        (status = 201, description = "Request created", body = MediaRequestResponse),
        (status = 401, description = "Authentication required", body = ErrorBody),
        (status = 404, description = "Candidate not found", body = ErrorBody),
        (status = 422, description = "Invalid request", body = ErrorBody),
        (status = 429, description = "Provider rate limit", body = ErrorBody),
        (status = 502, description = "Provider failure", body = ErrorBody),
        (status = 503, description = "No metadata providers configured", body = ErrorBody),
    )
)]
async fn create_provider(
    State(state): State<crate::AppState>,
    State(enrichment): State<Option<EnrichmentService>>,
    auth: AuthUser,
    Json(body): Json<CreateMediaRequestRequest>,
) -> Result<(StatusCode, Json<MediaRequestResponse>), ApiError> {
    let enrichment = enrichment.ok_or_else(provider_unavailable)?;
    let library_type = parse_library_type(&body.media_type)?;
    validate_provider_name(&body.provider)?;
    validate_provider_id(&body.provider_id)?;
    let metadata = enrichment
        .fetch_candidate_summary(&body.provider, &body.provider_id, library_type)
        .await
        .map_err(provider_error)?;
    ensure_metadata_matches(&metadata.media_type, library_type)?;
    let request = state
        .request_service
        .create_from_provider(auth.id(), &metadata, body.note.as_deref())
        .await?;
    Ok((
        StatusCode::CREATED,
        Json(MediaRequestResponse::from_request(&request, None)),
    ))
}

/// Create a manual request — the provider-unavailable fallback.
///
/// This endpoint does not require providers and accepts no provider fields.
/// The UI only reveals this form when search/preview/create failed; the server
/// enforces the shape, not the outage history.
#[utoipa::path(
    post,
    path = "/api/v1/requests/manual",
    tag = "requests",
    request_body = CreateManualMediaRequestRequest,
    responses(
        (status = 201, description = "Manual request created", body = MediaRequestResponse),
        (status = 401, description = "Authentication required", body = ErrorBody),
        (status = 422, description = "Invalid title or description", body = ErrorBody),
    )
)]
async fn create_manual(
    State(service): State<MediaRequestService>,
    auth: AuthUser,
    Json(body): Json<CreateManualMediaRequestRequest>,
) -> Result<(StatusCode, Json<MediaRequestResponse>), ApiError> {
    let request = service
        .create_manual(auth.id(), &body.title, body.description.as_deref())
        .await?;
    Ok((
        StatusCode::CREATED,
        Json(MediaRequestResponse::from_request(&request, None)),
    ))
}

/// List the caller's own requests, newest first.
#[utoipa::path(
    get,
    path = "/api/v1/requests",
    tag = "requests",
    params(
        ("page" = Option<i64>, Query, description = "0-based page (default 0)"),
        ("per_page" = Option<i64>, Query, description = "Page size (default 20, max 100)"),
    ),
    responses(
        (status = 200, description = "The caller's requests", body = MediaRequestListResponse),
        (status = 401, description = "Authentication required", body = ErrorBody),
    )
)]
async fn list_own(
    State(state): State<crate::AppState>,
    auth: AuthUser,
    Query(query): Query<RequestPageQuery>,
) -> Result<Json<MediaRequestListResponse>, ApiError> {
    let (page, per_page) = query.page_and_size();
    let (items, total) = state
        .request_service
        .list_own(auth.id(), page, per_page)
        .await?;
    let viewer = auth.viewer(&state.library_service).await?;
    let items = state
        .request_service
        .with_existing_entities(items, &viewer)
        .await?;
    Ok(Json(MediaRequestListResponse::new(
        items
            .into_iter()
            .map(|(request, existing)| MediaRequestResponse::from_request(&request, existing))
            .collect(),
        total,
        page,
        per_page,
    )))
}

/// Withdraw one of the caller's own pending requests.
#[utoipa::path(
    delete,
    path = "/api/v1/requests/{id}",
    tag = "requests",
    params(("id" = String, Path, description = "Media request id")),
    responses(
        (status = 204, description = "Request withdrawn"),
        (status = 401, description = "Authentication required", body = ErrorBody),
        (status = 404, description = "Request not found", body = ErrorBody),
        (status = 409, description = "Request was already resolved", body = ErrorBody),
        (status = 422, description = "Invalid id", body = ErrorBody),
    )
)]
async fn withdraw(
    State(service): State<MediaRequestService>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    let id = MediaRequestId::parse_str(&id)?;
    service.withdraw(id, auth.id()).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Admin inbox, newest first, optionally filtered by status.
#[utoipa::path(
    get,
    path = "/api/v1/admin/requests",
    tag = "requests",
    params(
        ("status" = Option<String>, Query, description = "all, pending, added, declined, or exists"),
        ("page" = Option<i64>, Query, description = "0-based page (default 0)"),
        ("per_page" = Option<i64>, Query, description = "Page size (default 20, max 100)"),
    ),
    responses(
        (status = 200, description = "All requests", body = AdminMediaRequestListResponse),
        (status = 401, description = "Authentication required", body = ErrorBody),
        (status = 403, description = "Admin only", body = ErrorBody),
        (status = 422, description = "Invalid status", body = ErrorBody),
    )
)]
async fn list_admin(
    State(state): State<crate::AppState>,
    auth: AuthUser,
    Query(query): Query<AdminRequestQuery>,
) -> Result<Json<AdminMediaRequestListResponse>, ApiError> {
    require_admin(&auth)?;
    let status = parse_status_filter(query.status.as_deref())?;
    let page = query.page.unwrap_or(0).max(0);
    let per_page = query
        .per_page
        .unwrap_or(DEFAULT_PAGE_SIZE)
        .clamp(1, MAX_PAGE_SIZE);
    let (items, total) = state
        .request_service
        .list_admin(status, page, per_page)
        .await?;
    let pending_count = match status {
        // The filtered total *is* the pending count — no second scan.
        Some(RequestStatus::Pending) => total,
        _ => state.request_service.pending_count().await?,
    };
    Ok(Json(AdminMediaRequestListResponse::new(
        items
            .iter()
            .map(AdminMediaRequestResponse::from_admin)
            .collect(),
        total,
        page,
        per_page,
        pending_count,
    )))
}

/// The pending count behind the admin rail badge — one covering-index count,
/// never the full inbox list.
#[utoipa::path(
    get,
    path = "/api/v1/admin/requests/pending-count",
    tag = "requests",
    responses(
        (status = 200, description = "Pending request count", body = PendingRequestCountResponse),
        (status = 401, description = "Authentication required", body = ErrorBody),
        (status = 403, description = "Admin only", body = ErrorBody),
    )
)]
async fn pending_count(
    State(service): State<MediaRequestService>,
    auth: AuthUser,
) -> Result<Json<PendingRequestCountResponse>, ApiError> {
    require_admin(&auth)?;
    Ok(Json(PendingRequestCountResponse {
        pending_count: service.pending_count().await?,
    }))
}

/// Resolve a pending request as added, declined, or exists. Admin only.
#[utoipa::path(
    post,
    path = "/api/v1/admin/requests/{id}/resolve",
    tag = "requests",
    request_body = ResolveMediaRequestRequest,
    params(("id" = String, Path, description = "Media request id")),
    responses(
        (status = 200, description = "Request resolved", body = MediaRequestResponse),
        (status = 401, description = "Authentication required", body = ErrorBody),
        (status = 403, description = "Admin only", body = ErrorBody),
        (status = 404, description = "Request not found", body = ErrorBody),
        (status = 409, description = "Request was already resolved", body = ErrorBody),
        (status = 422, description = "Invalid id or action", body = ErrorBody),
    )
)]
async fn resolve(
    State(state): State<crate::AppState>,
    auth: AuthUser,
    Path(id): Path<String>,
    Json(body): Json<ResolveMediaRequestRequest>,
) -> Result<Json<MediaRequestResponse>, ApiError> {
    require_admin(&auth)?;
    let status = RequestStatus::from_str(&body.action)?;
    if status.is_pending() {
        return Err(ApiError::UnprocessableEntity(
            "action must be added, declined, or exists".into(),
        ));
    }
    let request = state
        .request_service
        .resolve(MediaRequestId::parse_str(&id)?, auth.id(), status)
        .await?;
    Ok(Json(MediaRequestResponse::from_request(&request, None)))
}

fn provider_unavailable() -> ApiError {
    ApiError::ServiceUnavailable("no metadata providers configured on this server".into())
}

/// Map provider failures to HTTP. A stale candidate id is a 404, not the
/// generic 500 `Exhausted` receives elsewhere.
fn provider_error(error: EnrichmentError) -> ApiError {
    match error {
        EnrichmentError::Gateway(GatewayError::Exhausted) => {
            ApiError::NotFound("title not found on the metadata provider".into())
        }
        other => ApiError::from(ServiceError::from(other)),
    }
}

fn parse_library_type(value: &str) -> Result<LibraryType, ApiError> {
    match value {
        "movie" => Ok(LibraryType::Movie),
        "tv" => Ok(LibraryType::Tv),
        other => Err(ApiError::UnprocessableEntity(format!(
            "media_type must be 'movie' or 'tv' (got '{other}')"
        ))),
    }
}

/// Search types for the explorer. An explicit `movie`/`tv` narrows the search;
/// omitting the parameter searches both — the UI defaults to "all".
fn parse_search_types(value: Option<&str>) -> Result<Vec<LibraryType>, ApiError> {
    match value.map(str::trim) {
        None | Some("") | Some("all") => Ok(vec![LibraryType::Movie, LibraryType::Tv]),
        Some(other) => Ok(vec![parse_library_type(other)?]),
    }
}

/// The request media type of a provider result; music/other are not
/// requestable.
fn request_media_type(media_type: &ProviderMediaType) -> Option<RequestMediaType> {
    match media_type {
        ProviderMediaType::Movie => Some(RequestMediaType::Movie),
        ProviderMediaType::Tv => Some(RequestMediaType::Tv),
        ProviderMediaType::Music | ProviderMediaType::Other(_) => None,
    }
}

fn validate_query(value: &str) -> Result<String, ApiError> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(ApiError::UnprocessableEntity(
            "query must not be empty".into(),
        ));
    }
    Ok(mariner_core::util::truncate_chars(trimmed, 200).to_owned())
}

fn validate_provider_name(value: &str) -> Result<(), ApiError> {
    if value.trim().is_empty() {
        return Err(ApiError::UnprocessableEntity(
            "provider must not be empty".into(),
        ));
    }
    if value.len() > 100 {
        return Err(ApiError::UnprocessableEntity("provider is too long".into()));
    }
    Ok(())
}

fn validate_provider_id(value: &str) -> Result<(), ApiError> {
    if value.trim().is_empty() {
        return Err(ApiError::UnprocessableEntity(
            "provider_id must not be empty".into(),
        ));
    }
    if value.len() > 256 || !crate::routes::admin::validate_provider_id_shape(value) {
        return Err(ApiError::UnprocessableEntity(
            "provider_id must be a single path-safe identifier".into(),
        ));
    }
    Ok(())
}

fn ensure_metadata_matches(
    actual: &ProviderMediaType,
    wanted: LibraryType,
) -> Result<(), ApiError> {
    let actual = match actual {
        ProviderMediaType::Movie => LibraryType::Movie,
        ProviderMediaType::Tv => LibraryType::Tv,
        ProviderMediaType::Music | ProviderMediaType::Other(_) => {
            return Err(ApiError::UnprocessableEntity(
                "only movies and TV shows can be requested".into(),
            ))
        }
    };
    if actual != wanted {
        return Err(ApiError::UnprocessableEntity(
            "provider id does not match media_type".into(),
        ));
    }
    Ok(())
}

fn parse_status_filter(value: Option<&str>) -> Result<Option<RequestStatus>, ApiError> {
    match value {
        None | Some("all") => Ok(None),
        Some(raw) => Ok(Some(RequestStatus::from_str(raw)?)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_helpers::{authenticated_test_state, body_json};
    use axum::body::Body;
    use axum::http::Request;
    use axum::Router;
    use mariner_core::event_subscribers::ActivityFeedSubscriber;
    use mariner_core::events::EventBus;
    use mariner_core::services::EnrichmentService;
    use mariner_core::test_support::{self, TestDb};
    use mariner_core::{Gateway, StubProvider};
    use std::sync::Arc;
    use tower::ServiceExt;

    async fn state_with_stub_providers() -> (crate::AppState, String, TestDb) {
        let db = test_support::test_db().await;
        let stub = Arc::new(StubProvider::new());
        let gateway = Gateway::new()
            .with_match_providers(mariner_core::LibraryType::Movie, vec![stub.clone()])
            .with_match_providers(mariner_core::LibraryType::Tv, vec![stub]);
        let enrichment =
            EnrichmentService::new(db.pool.clone(), gateway, EventBus::new(), db.handle.clone());
        let mut state = crate::AppState::new(db.pool.clone(), None)
            .with_write_actor_all(&db.handle)
            .with_enrichment(enrichment);
        let sub = ActivityFeedSubscriber::new(state.activity_feed_service.clone());
        state.events.subscribe(sub);

        let admin = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .expect("register admin");
        let token = state
            .auth_service
            .create_session(admin.id)
            .await
            .expect("admin session");
        (state, token, db)
    }

    async fn standard_session(state: &crate::AppState, username: &str) -> String {
        let user = state
            .user_service
            .create_user(username, "password", None, false)
            .await
            .expect("create standard user");
        state
            .auth_service
            .create_session(user.id)
            .await
            .expect("standard session")
    }

    fn app(state: crate::AppState) -> Router {
        router().with_state(state)
    }

    fn get(uri: &str, token: &str) -> Request<Body> {
        Request::builder()
            .method("GET")
            .uri(uri)
            .header("cookie", format!("mariner_session={token}"))
            .body(Body::empty())
            .unwrap()
    }

    fn post(uri: &str, token: &str, body: &str) -> Request<Body> {
        Request::builder()
            .method("POST")
            .uri(uri)
            .header("cookie", format!("mariner_session={token}"))
            .header("content-type", "application/json")
            .body(Body::from(body.to_owned()))
            .unwrap()
    }

    fn delete(uri: &str, token: &str) -> Request<Body> {
        Request::builder()
            .method("DELETE")
            .uri(uri)
            .header("cookie", format!("mariner_session={token}"))
            .body(Body::empty())
            .unwrap()
    }

    #[tokio::test]
    async fn search_returns_provider_candidates_for_a_standard_user() {
        let (state, _admin_token, _db) = state_with_stub_providers().await;
        let token = standard_session(&state, "viewer").await;
        let res = app(state)
            .oneshot(get(
                "/api/v1/requests/search?query=Inception&media_type=movie",
                &token,
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert!(!body.as_array().unwrap().is_empty());
        assert_eq!(body[0]["provider"], "stub");
        assert_eq!(body[0]["media_type"], "movie");
        assert_eq!(body[0]["in_library"], false);
        assert!(body[0]["overview"].as_str().unwrap().contains("dream"));
        assert!(body[0]["poster_url"].as_str().is_some());
    }

    #[tokio::test]
    async fn search_without_a_media_type_returns_movies_and_tv() {
        let (state, _admin_token, _db) = state_with_stub_providers().await;
        let token = standard_session(&state, "viewer").await;
        let res = app(state)
            .oneshot(get("/api/v1/requests/search?query=Matrix", &token))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        let types: Vec<&str> = body
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|row| row["media_type"].as_str())
            .collect();
        assert!(types.contains(&"movie"), "expected a movie hit: {types:?}");
        assert!(types.contains(&"tv"), "expected a TV hit: {types:?}");
    }

    #[tokio::test]
    async fn search_marks_a_title_already_in_the_library() {
        let (state, admin_token, db) = state_with_stub_providers().await;
        let library =
            test_support::seed_library(&db.handle, "Movies", mariner_core::LibraryType::Movie, "")
                .await;
        let item =
            test_support::seed_media_item(&db.handle, &library.id, "/media/inception.mkv").await;
        test_support::seed_provider_id(
            &db.handle,
            mariner_core::ProviderIdEntity::Movie,
            item.id.as_str(),
            "stub",
            "stub-movie-inception",
        )
        .await;

        let res = app(state)
            .oneshot(get(
                "/api/v1/requests/search?query=Inception&media_type=movie",
                &admin_token,
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body[0]["in_library"], true);
    }

    #[tokio::test]
    async fn search_without_providers_is_503() {
        let (state, token, _db) = authenticated_test_state().await;
        let res = app(state)
            .oneshot(get(
                "/api/v1/requests/search?query=Inception&media_type=movie",
                &token,
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::SERVICE_UNAVAILABLE);
    }

    #[tokio::test]
    async fn search_validates_query_and_media_type() {
        let (state, _admin_token, _db) = state_with_stub_providers().await;
        let token = standard_session(&state, "viewer").await;
        let app = app(state);

        let res = app
            .clone()
            .oneshot(get(
                "/api/v1/requests/search?query=&media_type=movie",
                &token,
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);

        let res = app
            .oneshot(get(
                "/api/v1/requests/search?query=Inception&media_type=music",
                &token,
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    }

    #[tokio::test]
    async fn create_provider_request_snapshots_server_metadata() {
        let (state, _admin_token, _db) = state_with_stub_providers().await;
        let token = standard_session(&state, "viewer").await;
        let res = app(state)
            .oneshot(post(
                "/api/v1/requests",
                &token,
                r#"{"provider":"stub","provider_id":"stub-movie-inception","media_type":"movie","note":"  please  "}"#,
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::CREATED);
        let body = body_json(res).await;
        assert_eq!(body["source"], "provider");
        assert_eq!(body["title"], "Inception");
        assert_eq!(body["status"], "pending");
        assert_eq!(body["note"], "please");
        assert_eq!(body["media_type"], "movie");
    }

    #[tokio::test]
    async fn manual_request_works_without_providers() {
        let (state, token, _db) = authenticated_test_state().await;
        let res = app(state)
            .oneshot(post(
                "/api/v1/requests/manual",
                &token,
                r#"{"title":"  A rare film  ","description":"1999 director's cut"}"#,
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::CREATED);
        let body = body_json(res).await;
        assert_eq!(body["source"], "manual");
        assert_eq!(body["title"], "A rare film");
        assert_eq!(body["description"], "1999 director's cut");
        assert!(body["provider"].is_null());
        assert!(body["media_type"].is_null());
    }

    #[tokio::test]
    async fn list_own_is_scoped_to_the_caller() {
        let (state, _admin_token, _db) = state_with_stub_providers().await;
        let alice = standard_session(&state, "alice").await;
        let bob = standard_session(&state, "bob").await;
        let app = app(state);

        app.clone()
            .oneshot(post(
                "/api/v1/requests/manual",
                &alice,
                r#"{"title":"Alice"}"#,
            ))
            .await
            .unwrap();
        app.clone()
            .oneshot(post("/api/v1/requests/manual", &bob, r#"{"title":"Bob"}"#))
            .await
            .unwrap();

        let res = app.oneshot(get("/api/v1/requests", &alice)).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["total"], 1);
        assert_eq!(body["items"][0]["title"], "Alice");
    }

    #[tokio::test]
    async fn withdraw_is_owner_and_pending_only() {
        let (state, _admin_token, _db) = state_with_stub_providers().await;
        let alice = standard_session(&state, "alice").await;
        let bob = standard_session(&state, "bob").await;
        let app = app(state);

        let res = app
            .clone()
            .oneshot(post(
                "/api/v1/requests/manual",
                &alice,
                r#"{"title":"Withdraw me"}"#,
            ))
            .await
            .unwrap();
        let body = body_json(res).await;
        let id = body["id"].as_str().unwrap().to_owned();

        let res = app
            .clone()
            .oneshot(delete(&format!("/api/v1/requests/{id}"), &bob))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);

        let res = app
            .clone()
            .oneshot(delete(&format!("/api/v1/requests/{id}"), &alice))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NO_CONTENT);

        let res = app
            .oneshot(delete(&format!("/api/v1/requests/{id}"), &alice))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn search_with_a_gateway_but_no_providers_is_503() {
        let db = test_support::test_db().await;
        let gateway = Gateway::new();
        let enrichment =
            EnrichmentService::new(db.pool.clone(), gateway, EventBus::new(), db.handle.clone());
        let mut state = crate::AppState::new(db.pool.clone(), None)
            .with_write_actor_all(&db.handle)
            .with_enrichment(enrichment);
        let sub = ActivityFeedSubscriber::new(state.activity_feed_service.clone());
        state.events.subscribe(sub);
        let admin = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .expect("register admin");
        let token = state
            .auth_service
            .create_session(admin.id)
            .await
            .expect("admin session");

        // The default "all" search must not degrade to a dead-end empty list:
        // no provider answered, so the client needs the manual fallback.
        let res = app(state)
            .oneshot(get("/api/v1/requests/search?query=Inception", &token))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::SERVICE_UNAVAILABLE);
    }

    #[tokio::test]
    async fn pending_count_is_admin_only_and_matches_the_inbox() {
        let (state, admin_token, _db) = state_with_stub_providers().await;
        let viewer = standard_session(&state, "viewer").await;
        let app = app(state);

        app.clone()
            .oneshot(post(
                "/api/v1/requests/manual",
                &viewer,
                r#"{"title":"Count me"}"#,
            ))
            .await
            .unwrap();

        let res = app
            .clone()
            .oneshot(get("/api/v1/admin/requests/pending-count", &viewer))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);

        let res = app
            .oneshot(get("/api/v1/admin/requests/pending-count", &admin_token))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(body_json(res).await["pending_count"], 1);
    }

    #[tokio::test]
    async fn admin_list_is_gated_and_includes_pending_count() {
        let (state, admin_token, _db) = state_with_stub_providers().await;
        let viewer = standard_session(&state, "viewer").await;
        let app = app(state);

        app.clone()
            .oneshot(post(
                "/api/v1/requests/manual",
                &viewer,
                r#"{"title":"Need this"}"#,
            ))
            .await
            .unwrap();

        let res = app
            .clone()
            .oneshot(get("/api/v1/admin/requests", &viewer))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);

        let res = app
            .oneshot(get("/api/v1/admin/requests", &admin_token))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["total"], 1);
        assert_eq!(body["pending_count"], 1);
        assert_eq!(body["items"][0]["requester_username"], "viewer");
        assert_eq!(body["items"][0]["request"]["source"], "manual");
    }

    #[tokio::test]
    async fn admin_resolve_is_gated_and_transitions_once() {
        let (state, admin_token, _db) = state_with_stub_providers().await;
        let viewer = standard_session(&state, "viewer").await;
        let app = app(state);

        let res = app
            .clone()
            .oneshot(post(
                "/api/v1/requests/manual",
                &viewer,
                r#"{"title":"Resolve me"}"#,
            ))
            .await
            .unwrap();
        let body = body_json(res).await;
        let id = body["id"].as_str().unwrap().to_owned();

        let res = app
            .clone()
            .oneshot(post(
                &format!("/api/v1/admin/requests/{id}/resolve"),
                &viewer,
                r#"{"action":"added"}"#,
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);

        let res = app
            .clone()
            .oneshot(post(
                &format!("/api/v1/admin/requests/{id}/resolve"),
                &admin_token,
                r#"{"action":"added"}"#,
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["status"], "added");
        assert!(body["resolved_at"].is_number());

        let res = app
            .clone()
            .oneshot(post(
                &format!("/api/v1/admin/requests/{id}/resolve"),
                &admin_token,
                r#"{"action":"declined"}"#,
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::CONFLICT);

        let res = app
            .oneshot(post(
                &format!("/api/v1/admin/requests/{id}/resolve"),
                &admin_token,
                r#"{"action":"pending"}"#,
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    }

    #[tokio::test]
    async fn admin_list_links_a_provider_request_to_an_existing_item() {
        let (state, admin_token, db) = state_with_stub_providers().await;
        let viewer = standard_session(&state, "viewer").await;
        let app = app(state);

        let request = app
            .clone()
            .oneshot(post(
                "/api/v1/requests",
                &viewer,
                r#"{"provider":"stub","provider_id":"stub-movie-inception","media_type":"movie"}"#,
            ))
            .await
            .unwrap();
        assert_eq!(request.status(), StatusCode::CREATED);

        let item_id = mariner_core::ItemId::new().to_string();
        test_support::seed_provider_id(
            &db.handle,
            mariner_core::ProviderIdEntity::Movie,
            &item_id,
            "stub",
            "stub-movie-inception",
        )
        .await;

        let res = app
            .oneshot(get("/api/v1/admin/requests", &admin_token))
            .await
            .unwrap();
        let body = body_json(res).await;
        assert_eq!(
            body["items"][0]["request"]["existing_entity_id"].as_str(),
            Some(item_id.as_str())
        );
    }

    #[tokio::test]
    async fn own_list_links_an_owned_request_to_the_library_item() {
        let (state, admin_token, db) = state_with_stub_providers().await;
        let library =
            test_support::seed_library(&db.handle, "Movies", mariner_core::LibraryType::Movie, "")
                .await;
        let item =
            test_support::seed_media_item(&db.handle, &library.id, "/media/inception.mkv").await;
        test_support::seed_provider_id(
            &db.handle,
            mariner_core::ProviderIdEntity::Movie,
            item.id.as_str(),
            "stub",
            "stub-movie-inception",
        )
        .await;

        let app = app(state);
        let created = app
            .clone()
            .oneshot(post(
                "/api/v1/requests",
                &admin_token,
                r#"{"provider":"stub","provider_id":"stub-movie-inception","media_type":"movie"}"#,
            ))
            .await
            .unwrap();
        assert_eq!(created.status(), StatusCode::CREATED);

        let res = app
            .oneshot(get("/api/v1/requests", &admin_token))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(
            body["items"][0]["existing_entity_id"].as_str(),
            Some(item.id.as_str())
        );
    }
}
