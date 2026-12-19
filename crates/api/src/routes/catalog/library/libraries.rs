//! Library browsing endpoints — list, detail, and paginated items. Responses use
//! DTOs distinct from the domain structs so schema changes stay non-breaking.

use crate::error::ApiError;
use crate::error::ErrorBody;
use crate::middleware::{AuthUser, require_admin};
use crate::routes::dto::{
    DetectedFolderResponse, LibraryResponse, PaginatedLibraryItemsResponse, ScanScheduleResponse,
};
use crate::routes::pagination::clamp_pagination;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use mariner_core::LibraryId;
use mariner_core::parental::ContentRestriction;
use mariner_core::scanner::ScanOrchestratorService;
use mariner_core::services::{LibraryService, ScheduleService};
use mariner_core::{LibraryType, ModelError};
use mariner_core::{SortDirection, SortField, SortKey};
use serde::Deserialize;
use std::str::FromStr;
use utoipa::ToSchema;

// Re-exported so existing imports (e.g. smart_playlists) keep working; new
// consumers should import from `super::pagination` directly.
pub use crate::routes::pagination::PaginationParams;

/// Routes for the libraries resource.
///
/// `detect-folders` is registered before `:id`; matchit prioritises static
/// segments over params regardless of order, and an API test guards it.
pub fn router() -> Router<crate::AppState> {
    Router::new()
        .route(
            "/api/v1/libraries",
            get(list_libraries).post(create_library),
        )
        .route("/api/v1/libraries/detect-folders", get(detect_folders))
        .route(
            "/api/v1/libraries/:id",
            get(get_library).put(update_library).delete(delete_library),
        )
        .route("/api/v1/libraries/:id/items", get(get_library_items))
        .route("/api/v1/scan-schedules", get(list_scan_schedules))
        .route(
            "/api/v1/libraries/:id/schedule",
            get(get_scan_schedule)
                .put(put_scan_schedule)
                .delete(delete_scan_schedule),
        )
}

/// Create a library (admin only).
#[derive(Debug, Deserialize, ToSchema)]
pub struct CreateLibraryRequest {
    /// Human-facing name (unique).
    name: String,
    /// `movie`, `tv`, `music` or `other`.
    r#type: String,
    /// Root folder on the server filesystem — must exist and be a directory.
    path: String,
    /// Optional content/matching language (e.g. `ar`, `ar-SA`, `Arabic`);
    /// omitted uses the server-wide metadata-language fallback.
    #[serde(default)]
    language: Option<String>,
}

/// Update a library (admin only). Omitted fields keep their values.
#[derive(Debug, Deserialize, ToSchema)]
pub struct UpdateLibraryRequest {
    name: Option<String>,
    r#type: Option<String>,
    /// Changing a path is rejected (409) once the library has items and a
    /// path — the path-lock rule.
    path: Option<String>,
    /// Per-library trickplay toggle (enables thumbnails without a rescan).
    #[serde(default)]
    trickplay_enabled: Option<bool>,
    /// Optional content/matching language; `null`/empty clears to inherit the
    /// server fallback, omitted keeps the current value.
    #[serde(default, deserialize_with = "deserialize_nullable_language")]
    #[schema(value_type = Option<String>)]
    language: Option<Option<String>>,
}

fn deserialize_nullable_language<'de, D>(
    deserializer: D,
) -> Result<Option<Option<String>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Option::<String>::deserialize(deserializer).map(Some)
}

/// Query parameters for `GET /libraries/{id}/items` — pagination plus the
/// optional `sort` mode (`title` default; also `added`, `year`).
#[derive(Debug, Deserialize)]
pub struct LibraryItemsParams {
    pub offset: Option<i64>,
    pub limit: Option<i64>,
    pub sort: Option<String>,
}

impl LibraryItemsParams {
    fn pagination(&self) -> PaginationParams {
        PaginationParams {
            offset: self.offset,
            limit: self.limit,
        }
    }
}

/// List all configured libraries.
///
/// Returns every library ordered by name, each with the count of media items
/// it contains.
#[utoipa::path(
    get,
    path = "/api/v1/libraries",
    responses(
        (status = 200, description = "List of libraries", body = Vec<LibraryResponse>),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "libraries"
)]
pub async fn list_libraries(
    State(service): State<LibraryService>,
    auth: AuthUser,
) -> Result<Json<Vec<LibraryResponse>>, ApiError> {
    // Standard users only see their granted libraries.
    let libraries = service.list_all(auth.is_admin(), &auth.id()).await?;

    let result = libraries
        .iter()
        .map(|l| LibraryResponse::from_library(&l.library, l.item_count))
        .collect();

    Ok(Json(result))
}

/// Get a single library by its id.
///
/// Returns detailed information including the count of media items.
#[utoipa::path(
    get,
    path = "/api/v1/libraries/{id}",
    responses(
        (status = 200, description = "Library details", body = LibraryResponse),
        (status = 404, description = "Library not found", body = ErrorBody),
        (status = 422, description = "Invalid id", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "libraries"
)]
pub async fn get_library(
    State(service): State<LibraryService>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<Json<LibraryResponse>, ApiError> {
    let restriction = ContentRestriction::for_session(
        auth.is_admin(),
        auth.profile.max_content_rating.as_deref(),
        auth.pin_override_active,
    );
    let lib_id = LibraryId::parse_str(&id)?;
    // An ungranted standard user gets the same 404 as a missing library — no
    // existence leak.
    if !service
        .can_access(auth.is_admin(), &auth.id(), &lib_id)
        .await?
    {
        return Err(ApiError::Model(ModelError::LibraryNotFound(
            lib_id.to_string(),
        )));
    }
    let lib = service.get_by_id(lib_id, restriction.as_ref()).await?;

    Ok(Json(LibraryResponse::from_library(
        &lib.library,
        lib.item_count,
    )))
}

/// Get paginated media items in a library.
///
/// Each item includes effective metadata (provider values with any manual
/// overrides layered on top). Items are ordered by path by default;
/// `?sort=added` orders by insert recency (newest first — the home screen's
/// "Recently added" row).
#[utoipa::path(
    get,
    path = "/api/v1/libraries/{id}/items",
    params(
        ("id" = String, Path, description = "Library id"),
        ("offset" = Option<i64>, Query, description = "Number of items to skip (default: 0)"),
        ("limit" = Option<i64>, Query, description = "Maximum items to return (default: 20, max: 100)"),
        ("sort" = Option<String>, Query, description = "Sort order: 'title' (default), 'added' (newest first), or 'year'"),
    ),
    responses(
        (status = 200, description = "Structured library entries with effective metadata", body = PaginatedLibraryItemsResponse),
        (status = 404, description = "Library not found", body = ErrorBody),
        (status = 422, description = "Invalid id", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "libraries"
)]
pub async fn get_library_items(
    State(state): State<crate::AppState>,
    auth: AuthUser,
    Path(library_id): Path<String>,
    Query(params): Query<LibraryItemsParams>,
) -> Result<Json<PaginatedLibraryItemsResponse>, ApiError> {
    let (offset, limit) = clamp_pagination(params.pagination());
    let viewer = auth.viewer(&state.library_service).await?;
    let result = state
        .browse_service
        .list_library_entries(
            LibraryId::parse_str(&library_id)?,
            offset,
            limit,
            library_sorts(params.sort.as_deref()),
            &viewer,
        )
        .await?;

    Ok(Json(PaginatedLibraryItemsResponse::from_result_localized(
        result,
        &auth.ui_language,
    )))
}

/// Map the documented `?sort=` vocabulary onto the engine's sort keys.
///
/// An unknown or absent value falls back to title ascending — the historical
/// default. The engine owns the ordering, so this is a naming boundary, not a
/// second sort implementation.
fn library_sorts(sort: Option<&str>) -> Vec<SortKey> {
    let key = |field, direction| SortKey { field, direction };
    match sort {
        Some("added") => vec![key(SortField::Added, SortDirection::Desc)],
        Some("year") => vec![key(SortField::Year, SortDirection::Desc)],
        _ => vec![key(SortField::Title, SortDirection::Asc)],
    }
}

/// Create a library (admin only).
#[utoipa::path(
    post,
    path = "/api/v1/libraries",
    tag = "libraries",
    request_body = CreateLibraryRequest,
    responses(
        (status = 201, description = "Library created", body = LibraryResponse),
        (status = 401, description = "Unauthorized", body = ErrorBody),
        (status = 403, description = "Forbidden — admin role required", body = ErrorBody),
        (status = 409, description = "A library with this name already exists", body = ErrorBody),
        (status = 422, description = "Invalid type or path (missing, nonexistent, not a directory)", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    )
)]
pub async fn create_library(
    State(state): State<crate::AppState>,
    auth: AuthUser,
    Json(req): Json<CreateLibraryRequest>,
) -> Result<(StatusCode, Json<LibraryResponse>), ApiError> {
    require_admin(&auth)?;
    let r#type = LibraryType::from_str(&req.r#type)?;
    let lib = state
        .library_service
        .create_with_language(req.name, r#type, req.path, req.language)
        .await?;
    Ok((
        StatusCode::CREATED,
        Json(LibraryResponse::from_library(&lib.library, lib.item_count)),
    ))
}

/// Update a library's name, type and/or path (admin only).
#[utoipa::path(
    put,
    path = "/api/v1/libraries/{id}",
    tag = "libraries",
    request_body = UpdateLibraryRequest,
    responses(
        (status = 200, description = "Library updated", body = LibraryResponse),
        (status = 401, description = "Unauthorized", body = ErrorBody),
        (status = 403, description = "Forbidden — admin role required", body = ErrorBody),
        (status = 404, description = "Library not found", body = ErrorBody),
        (status = 409, description = "Path change rejected — path is locked once the library has items", body = ErrorBody),
        (status = 422, description = "Invalid type or path", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    )
)]
pub async fn update_library(
    State(state): State<crate::AppState>,
    auth: AuthUser,
    Path(id): Path<String>,
    Json(req): Json<UpdateLibraryRequest>,
) -> Result<Json<LibraryResponse>, ApiError> {
    require_admin(&auth)?;
    let r#type = req
        .r#type
        .as_deref()
        .map(LibraryType::from_str)
        .transpose()?;
    let language = req
        .language
        .map(|value| value.filter(|raw| !raw.trim().is_empty()));
    let lib = state
        .library_service
        .update(mariner_core::services::UpdateLibraryParams {
            id: LibraryId::parse_str(&id)?,
            name: req.name,
            r#type,
            path: req.path,
            trickplay_enabled: req.trickplay_enabled,
            language,
        })
        .await?;
    Ok(Json(LibraryResponse::from_library(
        &lib.library,
        lib.item_count,
    )))
}

/// Delete a library and all of its metadata pointers (admin only).
///
/// Media files on disk are never touched. Refused (409) while a scan is
/// running for the library — cancel the scan first. See `LibraryService::delete`.
#[utoipa::path(
    delete,
    path = "/api/v1/libraries/{id}",
    tag = "libraries",
    responses(
        (status = 204, description = "Library deleted"),
        (status = 401, description = "Unauthorized", body = ErrorBody),
        (status = 403, description = "Forbidden — admin role required", body = ErrorBody),
        (status = 404, description = "Library not found", body = ErrorBody),
        (status = 409, description = "Cannot delete while a scan is running for this library", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    )
)]
pub async fn delete_library(
    State(orchestrator): State<ScanOrchestratorService>,
    State(service): State<LibraryService>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    require_admin(&auth)?;
    let library_id = LibraryId::parse_str(&id)?;
    if orchestrator.is_scanning(&library_id) {
        return Err(ApiError::Conflict(
            "cannot delete a library while it is being scanned — cancel the scan first".into(),
        ));
    }
    service.delete(library_id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Probe common media folders on the server for the setup wizard / library
/// form "Detect folders" helper (admin only).
///
/// Optional `?path=` scopes the probe to that folder's subdirectories — the
/// library form lists candidates under the path the admin has typed, so the
/// suggestions always respect the entered location.
#[utoipa::path(
    get,
    path = "/api/v1/libraries/detect-folders",
    params(
        ("path" = Option<String>, Query, description = "Scope the probe to this folder's subdirectories (optional)"),
    ),
    tag = "libraries",
    responses(
        (status = 200, description = "Detected media folders, sorted by size descending", body = Vec<DetectedFolderResponse>),
        (status = 401, description = "Unauthorized", body = ErrorBody),
        (status = 403, description = "Forbidden — admin role required", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    )
)]
pub async fn detect_folders(
    State(service): State<LibraryService>,
    auth: AuthUser,
    Query(params): Query<DetectFoldersParams>,
) -> Result<Json<Vec<DetectedFolderResponse>>, ApiError> {
    require_admin(&auth)?;
    let folders = service.detect_folders_for(params.path.as_deref()).await?;
    Ok(Json(
        folders
            .iter()
            .map(DetectedFolderResponse::from_detected)
            .collect(),
    ))
}

/// Query params for `GET /libraries/detect-folders`.
#[derive(Debug, Deserialize)]
pub struct DetectFoldersParams {
    /// Folder whose subdirectories to probe; absent/empty = the common media
    /// roots (`/media`, `/mnt`, `~/Videos`, …).
    pub path: Option<String>,
}

// ── Scan schedules ──────────────────────────────────────────────────────────

/// Body for `PUT /api/v1/libraries/{id}/schedule` — full replace.
#[derive(Debug, Deserialize, ToSchema)]
pub struct ScheduleRequest {
    /// Minutes between scheduled scans (min 15).
    pub interval_minutes: i64,
    pub enabled: bool,
}

/// Every scan schedule. Admin only.
#[utoipa::path(
    get,
    path = "/api/v1/scan-schedules",
    tag = "libraries",
    responses(
        (status = 200, description = "All scan schedules", body = Vec<ScanScheduleResponse>),
        (status = 401, description = "Unauthorized", body = ErrorBody),
        (status = 403, description = "Forbidden — admin role required", body = ErrorBody),
    )
)]
async fn list_scan_schedules(
    State(service): State<ScheduleService>,
    auth: AuthUser,
) -> Result<Json<Vec<ScanScheduleResponse>>, ApiError> {
    require_admin(&auth)?;
    let schedules = service.list().await?;
    Ok(Json(
        schedules
            .iter()
            .map(ScanScheduleResponse::from_schedule)
            .collect(),
    ))
}

/// The schedule for one library. Admin only.
#[utoipa::path(
    get,
    path = "/api/v1/libraries/{id}/schedule",
    tag = "libraries",
    params(
        ("id" = String, Path, description = "Library ID"),
    ),
    responses(
        (status = 200, description = "Scan schedule", body = ScanScheduleResponse),
        (status = 404, description = "No schedule or library not found", body = ErrorBody),
        (status = 422, description = "Invalid id", body = ErrorBody),
        (status = 401, description = "Unauthorized", body = ErrorBody),
        (status = 403, description = "Forbidden — admin role required", body = ErrorBody),
    )
)]
async fn get_scan_schedule(
    State(service): State<ScheduleService>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<Json<ScanScheduleResponse>, ApiError> {
    require_admin(&auth)?;
    let schedule = service.get(LibraryId::parse_str(&id)?).await?;
    Ok(Json(ScanScheduleResponse::from_schedule(&schedule)))
}

/// Create or replace a library's schedule. Admin only.
#[utoipa::path(
    put,
    path = "/api/v1/libraries/{id}/schedule",
    tag = "libraries",
    params(
        ("id" = String, Path, description = "Library ID"),
    ),
    request_body = ScheduleRequest,
    responses(
        (status = 200, description = "Schedule saved", body = ScanScheduleResponse),
        (status = 422, description = "Invalid id or interval below 15 minutes", body = ErrorBody),
        (status = 401, description = "Unauthorized", body = ErrorBody),
        (status = 403, description = "Forbidden — admin role required", body = ErrorBody),
    )
)]
async fn put_scan_schedule(
    State(service): State<ScheduleService>,
    auth: AuthUser,
    Path(id): Path<String>,
    Json(req): Json<ScheduleRequest>,
) -> Result<Json<ScanScheduleResponse>, ApiError> {
    require_admin(&auth)?;
    let schedule = service
        .upsert(
            LibraryId::parse_str(&id)?,
            req.interval_minutes,
            req.enabled,
        )
        .await?;
    Ok(Json(ScanScheduleResponse::from_schedule(&schedule)))
}

/// Delete a library's schedule. Admin only. Idempotent.
#[utoipa::path(
    delete,
    path = "/api/v1/libraries/{id}/schedule",
    tag = "libraries",
    params(
        ("id" = String, Path, description = "Library ID"),
    ),
    responses(
        (status = 204, description = "Schedule deleted"),
        (status = 422, description = "Invalid id", body = ErrorBody),
        (status = 401, description = "Unauthorized", body = ErrorBody),
        (status = 403, description = "Forbidden — admin role required", body = ErrorBody),
    )
)]
async fn delete_scan_schedule(
    State(service): State<ScheduleService>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    require_admin(&auth)?;
    service.delete(LibraryId::parse_str(&id)?).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::routes::pagination::{DEFAULT_PAGE_LIMIT, MAX_PAGE_LIMIT};
    use crate::test_helpers::authenticated_test_state;
    use crate::test_helpers::body_json;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use mariner_core::ItemId;
    use mariner_core::NewMediaMetadata;
    use mariner_core::SeasonId;
    use mariner_core::test_support::{now_secs, test_db};
    use mariner_core::write_actor::WriteActorHandle;
    use mariner_core::{Library, LibraryType};
    use tower::util::ServiceExt;

    async fn seed_library(handle: &WriteActorHandle, name: &str, type_: LibraryType) -> Library {
        mariner_core::test_support::seed_library(handle, name, type_, "").await
    }

    async fn seed_item(
        handle: &WriteActorHandle,
        library_id: LibraryId,
        path: &str,
        size: i64,
    ) -> mariner_core::MediaItem {
        let t = now_secs();
        mariner_core::test_support::seed_media_item_with(
            handle,
            &library_id,
            path,
            mariner_core::test_support::SeedMediaItemOptions {
                size,
                mtime: t,
                ..Default::default()
            },
        )
        .await
    }

    async fn seed_metadata(
        handle: &WriteActorHandle,
        media_item_id: ItemId,
        title: &str,
        year: Option<i64>,
    ) {
        let t = now_secs();
        mariner_core::test_support::insert_media_metadata(
            handle,
            &NewMediaMetadata::builder()
                .media_item_id(media_item_id)
                .title(title.to_owned())
                .year(year)
                .runtime(Some(120))
                .overview(Some("Test overview".to_owned()))
                .poster_url(Some("http://example.com/poster.jpg".to_owned()))
                .provider_id(Some("test-1".to_owned()))
                .provider(Some("test".to_owned()))
                .release_date(Some("2023-01-01".to_owned()))
                .vote_average(Some(7.5))
                .vote_count(Some(100))
                .content_rating(Some("R".to_owned()))
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("valid NewMediaMetadata"),
        )
        .await
        .expect("seed metadata");
    }

    #[tokio::test]
    async fn list_libraries_returns_all_libraries() {
        let db = test_db().await;

        seed_library(&db.handle, "Movies", LibraryType::Movie).await;
        seed_library(&db.handle, "TV Shows", LibraryType::Tv).await;

        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
        let user = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .expect("register admin");
        let token = state
            .auth_service
            .create_session(user.id)
            .await
            .expect("create session");
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/libraries")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        let libs = body.as_array().unwrap();
        assert_eq!(libs.len(), 2);
        assert_eq!(libs[0]["name"], "Movies");
        assert_eq!(libs[0]["type"], "movie");
        assert_eq!(libs[1]["name"], "TV Shows");
        assert_eq!(libs[1]["type"], "tv");
    }

    #[tokio::test]
    async fn list_libraries_returns_empty_array_when_none() {
        let (state, token, _db) = authenticated_test_state().await;
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/libraries")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body.as_array().unwrap().len(), 0);
    }

    #[tokio::test]
    async fn get_library_returns_library_by_id() {
        let db = test_db().await;

        let lib = seed_library(&db.handle, "Movies", LibraryType::Movie).await;

        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
        let user = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .expect("register admin");
        let token = state
            .auth_service
            .create_session(user.id)
            .await
            .expect("create session");
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/libraries/{}", lib.id))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["id"], lib.id.to_string());
        assert_eq!(body["name"], "Movies");
        assert_eq!(body["type"], "movie");
        assert_eq!(body["item_count"], 0);
    }

    #[tokio::test]
    async fn get_library_returns_404_for_nonexistent_id() {
        let (state, token, _db) = authenticated_test_state().await;
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/libraries/00000000-0000-4000-8000-000000000000")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::NOT_FOUND);
        let body = body_json(res).await;
        assert_eq!(body["code"], "not_found");
        assert!(
            body["message"]
                .as_str()
                .unwrap()
                .contains("00000000-0000-4000-8000-000000000000")
        );
    }

    #[tokio::test]
    async fn library_items_returns_paginated_items_with_metadata() {
        let db = test_db().await;

        let lib = seed_library(&db.handle, "Movies", LibraryType::Movie).await;

        for i in 0..3 {
            let item = seed_item(
                &db.handle,
                lib.id.clone(),
                &format!("/movies/movie_{}.mkv", i),
                1_000_000 * (i + 1),
            )
            .await;
            seed_metadata(&db.handle, item.id, &format!("Movie {}", i), Some(2020 + i)).await;
        }

        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
        let user = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .expect("register admin");
        let token = state
            .auth_service
            .create_session(user.id)
            .await
            .expect("create session");
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/api/v1/libraries/{}/items?offset=0&limit=2",
                        lib.id
                    ))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["total"], 3);
        assert_eq!(body["offset"], 0);
        assert_eq!(body["limit"], 2);
        assert_eq!(body["items"].as_array().unwrap().len(), 2);

        for entry in body["items"].as_array().unwrap() {
            assert_eq!(entry["kind"], "movie");
            let item = &entry["item"];
            assert!(
                item["title"].as_str().is_some(),
                "item should have a title from merged metadata"
            );
            assert!(item["genres"].is_array(), "item should have a genres array");
        }
    }

    #[tokio::test]
    async fn library_items_localize_cast_names_on_every_item_in_the_page() {
        let db = test_db().await;
        let lib = seed_library(&db.handle, "Movies", LibraryType::Movie).await;
        let t = now_secs();
        use mariner_core::write_actor::{SqlValue, TableName, WritePriority};

        for (index, (actor, translated)) in [
            ("Salloum Haddad", "سلوم حداد"),
            ("Bassem Yakhour", "باسم ياخور"),
        ]
        .into_iter()
        .enumerate()
        {
            let item = seed_item(
                &db.handle,
                lib.id.clone(),
                &format!("/movies/cast_{index}.mkv"),
                1_000_000 + index as i64,
            )
            .await;
            seed_metadata(
                &db.handle,
                item.id.clone(),
                &format!("Cast Movie {index}"),
                Some(2020 + index as i64),
            )
            .await;
            let person = mariner_core::test_support::seed_person(&db.handle, actor).await;
            mariner_core::test_support::credit_as_cast(
                &db.handle,
                &mariner_core::NewMediaItemCast {
                    media_item_id: item.id.clone(),
                    person_id: person.id.clone(),
                    character_name: Some("Lead".to_owned()),
                    billing_order: Some(0),
                    created_at: t,
                },
            )
            .await
            .expect("credit cast");
            db.handle
                .insert(
                    WritePriority::Low,
                    TableName::PersonTranslations,
                    vec![
                        "person_id",
                        "language",
                        "field",
                        "value",
                        "normalized_value",
                        "source",
                        "created_at",
                        "updated_at",
                    ],
                    vec![
                        SqlValue::text(person.id.to_string()),
                        SqlValue::text("ar"),
                        SqlValue::text("name"),
                        SqlValue::text(translated),
                        SqlValue::text(mariner_core::normalize_name(translated)),
                        SqlValue::text("tmdb"),
                        SqlValue::integer(t),
                        SqlValue::integer(t),
                    ],
                )
                .await
                .expect("person translation");
        }

        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
        let user = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .expect("register admin");
        let token = state
            .auth_service
            .create_session(user.id)
            .await
            .expect("create session");
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/api/v1/libraries/{}/items?offset=0&limit=10",
                        lib.id
                    ))
                    .header("cookie", format!("mariner_session={token}"))
                    .header("accept-language", "ar")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        let items = body["items"].as_array().unwrap();
        assert_eq!(items.len(), 2);
        let names: Vec<&str> = items
            .iter()
            .map(|entry| entry["item"]["cast"][0]["name"].as_str().unwrap())
            .collect();
        assert!(
            names.contains(&"سلوم حداد") && names.contains(&"باسم ياخور"),
            "every item in the page must carry its localized cast names: {names:?}"
        );
    }

    #[tokio::test]
    async fn library_items_paginates_past_boundary() {
        let db = test_db().await;

        let lib = seed_library(&db.handle, "Music", LibraryType::Music).await;

        for i in 0..5 {
            let item = seed_item(
                &db.handle,
                lib.id.clone(),
                &format!("/music/track_{}.flac", i),
                10_000_000,
            )
            .await;
            seed_metadata(&db.handle, item.id, &format!("Track {}", i), Some(2020)).await;
        }

        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
        let user = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .expect("register admin");
        let token = state
            .auth_service
            .create_session(user.id)
            .await
            .expect("create session");
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/api/v1/libraries/{}/items?offset=3&limit=2",
                        lib.id
                    ))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["total"], 5);
        assert_eq!(body["items"].as_array().unwrap().len(), 2);
        assert_eq!(body["items"][0]["item"]["title"], "Track 3");
        assert_eq!(body["items"][1]["item"]["title"], "Track 4");
    }

    #[tokio::test]
    async fn library_items_offset_exceeds_total_returns_empty_items() {
        let db = test_db().await;

        let lib = seed_library(&db.handle, "Movies", LibraryType::Movie).await;
        let item = seed_item(&db.handle, lib.id.clone(), "/movies/one.mkv", 1_000_000).await;
        seed_metadata(&db.handle, item.id, "One", None).await;

        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
        let user = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .expect("register admin");
        let token = state
            .auth_service
            .create_session(user.id)
            .await
            .expect("create session");
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/api/v1/libraries/{}/items?offset=100&limit=10",
                        lib.id
                    ))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["total"], 1);
        assert_eq!(body["items"].as_array().unwrap().len(), 0);
    }

    #[tokio::test]
    async fn library_items_returns_404_for_nonexistent_library() {
        let (state, token, _db) = authenticated_test_state().await;
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/libraries/00000000-0000-4000-8000-000000000000/items")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::NOT_FOUND);
        let body = body_json(res).await;
        assert_eq!(body["code"], "not_found");
    }

    #[tokio::test]
    async fn library_items_default_pagination_is_sane() {
        let db = test_db().await;

        let lib = seed_library(&db.handle, "Movies", LibraryType::Movie).await;

        // Insert 25 items (default limit is 20).
        for i in 0..25 {
            let item = seed_item(
                &db.handle,
                lib.id.clone(),
                &format!("/movies/movie_{}.mkv", i),
                1_000_000,
            )
            .await;
            seed_metadata(&db.handle, item.id, &format!("Movie {}", i), Some(2020)).await;
        }

        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
        let user = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .expect("register admin");
        let token = state
            .auth_service
            .create_session(user.id)
            .await
            .expect("create session");
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/libraries/{}/items", lib.id))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["total"], 25);
        assert_eq!(body["limit"], 20);
        assert_eq!(body["items"].as_array().unwrap().len(), 20);
    }

    #[tokio::test]
    async fn item_response_includes_effective_metadata() {
        let db = test_db().await;

        let lib = seed_library(&db.handle, "Movies", LibraryType::Movie).await;
        let item = seed_item(&db.handle, lib.id.clone(), "/movies/test.mkv", 1_000_000).await;
        seed_metadata(&db.handle, item.id, "Example Title", Some(2010)).await;

        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
        let user = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .expect("register admin");
        let token = state
            .auth_service
            .create_session(user.id)
            .await
            .expect("create session");
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/api/v1/libraries/{}/items?offset=0&limit=10",
                        lib.id
                    ))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["items"][0]["kind"], "movie");
        let item = &body["items"][0]["item"];
        assert_eq!(item["title"], "Example Title");
        assert_eq!(item["year"], 2010);
        assert_eq!(item["runtime"], 120);
        assert_eq!(item["overview"], "Test overview");
        // Artwork routes through the local image cache — presence of a route is
        // the contract, not the origin URL.
        assert!(
            item["poster_url"]
                .as_str()
                .unwrap()
                .starts_with("/api/v1/items/")
        );
        assert!(
            item["poster_url"]
                .as_str()
                .unwrap()
                .ends_with("/images/poster")
        );
        assert_eq!(item["provider"], "test");
        assert_eq!(item["release_date"], "2023-01-01");
        assert!((item["vote_average"].as_f64().unwrap() - 7.5).abs() < 0.001);
        assert_eq!(item["vote_count"], 100);
        assert_eq!(item["content_rating"], "R");
        assert!(item["genres"].is_array());
    }

    #[tokio::test]
    async fn item_without_metadata_is_hidden_from_listings() {
        let db = test_db().await;

        let lib = seed_library(&db.handle, "Movies", LibraryType::Movie).await;
        seed_item(&db.handle, lib.id.clone(), "/movies/no_meta.mkv", 1_000_000).await;

        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
        let user = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .expect("register admin");
        let token = state
            .auth_service
            .create_session(user.id)
            .await
            .expect("create session");
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/libraries/{}/items", lib.id))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert!(
            body["items"].as_array().unwrap().is_empty(),
            "an item without usable metadata is hidden from listings"
        );
    }

    #[tokio::test]
    async fn library_items_sort_added_orders_newest_first() {
        let db = test_db().await;

        let lib = seed_library(&db.handle, "Movies", LibraryType::Movie).await;
        // Insert out of path order; `sort=added` must return newest first.
        let a = seed_item(&db.handle, lib.id.clone(), "/movies/zzz.mkv", 100).await;
        seed_metadata(&db.handle, a.id, "Zzz", None).await;
        let b = seed_item(&db.handle, lib.id.clone(), "/movies/aaa.mkv", 100).await;
        seed_metadata(&db.handle, b.id, "Aaa", None).await;

        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
        let user = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .expect("register admin");
        let token = state
            .auth_service
            .create_session(user.id)
            .await
            .expect("create session");
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/api/v1/libraries/{}/items?sort=added&limit=10",
                        lib.id
                    ))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        let entries = body["items"].as_array().unwrap();
        assert_eq!(entries.len(), 2);
        // Newest insert first (the seed helper uses the same second timestamp,
        // so order falls back to id DESC — the two are distinguishable).
        assert_eq!(entries[0]["item"]["path"], "/movies/aaa.mkv");
        assert_eq!(entries[1]["item"]["path"], "/movies/zzz.mkv");
    }

    #[tokio::test]
    async fn clamp_pagination_enforces_upper_bound() {
        let params = PaginationParams {
            offset: Some(0),
            limit: Some(200),
        };
        let (_offset, limit) = clamp_pagination(params);
        assert_eq!(limit, MAX_PAGE_LIMIT);
    }

    #[tokio::test]
    async fn clamp_pagination_enforces_lower_bound() {
        let params = PaginationParams {
            offset: Some(0),
            limit: Some(0),
        };
        let (_offset, limit) = clamp_pagination(params);
        assert_eq!(limit, 1);
    }

    #[tokio::test]
    async fn clamp_pagination_uses_defaults() {
        let params = PaginationParams {
            offset: None,
            limit: None,
        };
        let (offset, limit) = clamp_pagination(params);
        assert_eq!(offset, 0);
        assert_eq!(limit, DEFAULT_PAGE_LIMIT);
    }

    fn json_body(value: serde_json::Value) -> Body {
        Body::from(value.to_string())
    }

    async fn standard_user_token(state: &crate::AppState) -> String {
        let user = state
            .user_service
            .create_user("viewer", "password", None, false)
            .await
            .expect("create standard user");
        state
            .auth_service
            .create_session(user.id)
            .await
            .expect("create session")
    }

    #[tokio::test]
    async fn create_library_returns_201() {
        let (state, token, _db) = authenticated_test_state().await;
        let dir = tempfile::tempdir().expect("temp dir");
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/libraries")
                    .header("cookie", format!("mariner_session={token}"))
                    .header("content-type", "application/json")
                    .body(json_body(serde_json::json!({
                        "name": "Movies",
                        "type": "movie",
                        "path": dir.path().to_string_lossy(),
                    })))
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::CREATED);
        let body = body_json(res).await;
        assert_eq!(body["name"], "Movies");
        assert_eq!(body["type"], "movie");
        assert_eq!(body["path"], dir.path().to_string_lossy().to_string());
        assert_eq!(body["scan_status"], "idle");
        assert!(body["last_scan_at"].is_null());
        assert_eq!(body["item_count"], 0);
    }

    #[tokio::test]
    async fn create_library_duplicate_name_returns_409() {
        let (state, token, _db) = authenticated_test_state().await;
        let dir = tempfile::tempdir().expect("temp dir");
        let app = router().with_state(state);

        let request = || {
            Request::builder()
                .method("POST")
                .uri("/api/v1/libraries")
                .header("cookie", format!("mariner_session={token}"))
                .header("content-type", "application/json")
                .body(json_body(serde_json::json!({
                    "name": "Movies",
                    "type": "movie",
                    "path": dir.path().to_string_lossy(),
                })))
                .unwrap()
        };

        let res = app.clone().oneshot(request()).await.unwrap();
        assert_eq!(res.status(), StatusCode::CREATED);

        let res = app.oneshot(request()).await.unwrap();
        assert_eq!(res.status(), StatusCode::CONFLICT);
        let body = body_json(res).await;
        assert_eq!(body["code"], "conflict");
    }

    #[tokio::test]
    async fn create_library_rejects_nonexistent_path_422() {
        let (state, token, _db) = authenticated_test_state().await;
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/libraries")
                    .header("cookie", format!("mariner_session={token}"))
                    .header("content-type", "application/json")
                    .body(json_body(serde_json::json!({
                        "name": "Movies",
                        "type": "movie",
                        "path": "/nonexistent/mariner/path",
                    })))
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let body = body_json(res).await;
        assert_eq!(body["code"], "unprocessable_entity");
        assert!(body["message"].as_str().unwrap().contains("does not exist"));
    }

    #[tokio::test]
    async fn create_library_requires_admin_403() {
        let db = test_db().await;
        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
        let token = standard_user_token(&state).await;
        let dir = tempfile::tempdir().expect("temp dir");
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/libraries")
                    .header("cookie", format!("mariner_session={token}"))
                    .header("content-type", "application/json")
                    .body(json_body(serde_json::json!({
                        "name": "Movies",
                        "type": "movie",
                        "path": dir.path().to_string_lossy(),
                    })))
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::FORBIDDEN);
        let body = body_json(res).await;
        assert_eq!(body["code"], "forbidden");
    }

    #[tokio::test]
    async fn update_library_changes_name_and_type() {
        let db = test_db().await;
        let created = seed_library(&db.handle, "Movies", LibraryType::Movie).await;

        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
        let user = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .expect("register admin");
        let token = state
            .auth_service
            .create_session(user.id)
            .await
            .expect("create session");
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/v1/libraries/{}", created.id))
                    .header("cookie", format!("mariner_session={token}"))
                    .header("content-type", "application/json")
                    .body(json_body(serde_json::json!({
                        "name": "Films",
                        "type": "tv",
                    })))
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["name"], "Films");
        assert_eq!(body["type"], "tv");
    }

    #[tokio::test]
    async fn update_library_path_locked_returns_409() {
        let db = test_db().await;
        let dir = tempfile::tempdir().expect("temp dir");
        // Library with a real path and one item — the path is locked.
        let created = mariner_core::services::LibraryService::new(db.pool.clone())
            .with_write_actor(db.handle.clone())
            .create(
                "Movies".into(),
                LibraryType::Movie,
                dir.path().to_string_lossy().into_owned(),
            )
            .await
            .expect("create library");
        seed_item(
            &db.handle,
            created.library.id.clone(),
            "/media/item.mkv",
            100,
        )
        .await;

        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
        let user = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .expect("register admin");
        let token = state
            .auth_service
            .create_session(user.id)
            .await
            .expect("create session");
        let app = router().with_state(state);

        let other = tempfile::tempdir().expect("other temp dir");
        let res = app
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/v1/libraries/{}", created.library.id))
                    .header("cookie", format!("mariner_session={token}"))
                    .header("content-type", "application/json")
                    .body(json_body(serde_json::json!({
                        "path": other.path().to_string_lossy(),
                    })))
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::CONFLICT);
        let body = body_json(res).await;
        assert_eq!(body["code"], "conflict");
        assert!(body["message"].as_str().unwrap().contains("locked"));
    }

    #[tokio::test]
    async fn delete_library_returns_204_and_removes_it() {
        let db = test_db().await;
        let lib = seed_library(&db.handle, "Movies", LibraryType::Movie).await;

        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
        let user = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .expect("register admin");
        let token = state
            .auth_service
            .create_session(user.id)
            .await
            .expect("create session");
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri(format!("/api/v1/libraries/{}", lib.id))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::NO_CONTENT);
    }

    #[tokio::test]
    async fn delete_library_cleans_up_items_trickplay_files_and_rows() {
        use mariner_core::services::CacheCleaner;

        let db = test_db().await;
        let lib = seed_library(&db.handle, "Movies", LibraryType::Movie).await;

        // Per-item sprite/subtitle dirs live under these temp dirs and must be
        // removed when the library (and its items) are deleted.
        let trickplay_dir = tempfile::tempdir().expect("trickplay tempdir");
        let subtitle_dir = tempfile::tempdir().expect("subtitle tempdir");
        let download_dir = tempfile::tempdir().expect("download tempdir");
        let images_dir = tempfile::tempdir().expect("images tempdir");

        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
        let state = state.with_cleaners(CacheCleaner::new(
            subtitle_dir.path().to_path_buf(),
            trickplay_dir.path().to_path_buf(),
            images_dir.path().to_path_buf(),
            tempfile::tempdir()
                .expect("remux tempdir")
                .path()
                .to_path_buf(),
        ));

        let user = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .expect("register admin");
        let user_id = user.id.clone();
        let token = state
            .auth_service
            .create_session(user.id)
            .await
            .expect("create session");

        // Two items, each with a trickplay sprite, a subtitle file, and a
        // download row + file. The rows are seeded directly because the repos
        // are private to core.
        let mut item_ids = Vec::new();
        for n in 0..2 {
            let item = seed_item(
                &db.handle,
                lib.id.clone(),
                &format!("/tmp/movies/lib{}.mkv", n),
                1024,
            )
            .await;
            item_ids.push(item.id.clone());

            let sprite_dir = trickplay_dir.path().join(item.id.to_string());
            std::fs::create_dir_all(&sprite_dir).unwrap();
            std::fs::write(sprite_dir.join("sprite.jpg"), b"jpg").unwrap();
            mariner_core::models::trickplay::store_trickplay_data(
                &db.pool,
                &db.handle,
                item.id.clone(),
                &mariner_core::TrickplaySpriteResult {
                    frame_count: 72,
                    interval_seconds: 10,
                    thumb_width: 320,
                    thumb_height: 180,
                    tile_columns: 10,
                    tile_rows: 8,
                    sprite_path: format!("{}/sprite.jpg", item.id),
                    manifest_json: r#"[{"t":0,"x":0,"y":0}]"#.to_string(),
                },
                now_secs(),
            )
            .await
            .expect("store trickplay row");

            let subtitle_cache = subtitle_dir.path().join(item.id.to_string());
            std::fs::create_dir_all(&subtitle_cache).unwrap();
            std::fs::write(subtitle_cache.join("track.vtt"), b"WEBVTT").unwrap();
            mariner_core::models::subtitle::insert_or_ignore(
                &db.handle,
                &mariner_core::NewSubtitle {
                    media_item_id: item.id.clone(),
                    language: None,
                    title: None,
                    format: "vtt".to_string(),
                    source: mariner_core::SubtitleSource::External,
                    forced: false,
                    is_default: false,
                    hearing_impaired: false,
                    track_index: None,
                    file_path: None,
                    converted_path: Some(
                        subtitle_cache
                            .join("track.vtt")
                            .to_string_lossy()
                            .to_string(),
                    ),
                    provider: None,
                    provider_file_id: None,
                    created_at: now_secs(),
                    updated_at: now_secs(),
                },
            )
            .await
            .expect("store subtitle row");

            let download_file = download_dir.path().join(format!("dl-{}", item.id));
            std::fs::write(&download_file, b"mp4").unwrap();
            let download_id = mariner_core::DownloadId::new();
            let created = now_secs();
            mariner_core::models::download::insert(
                &db.handle,
                &mariner_core::models::download::NewDownload {
                    id: download_id.clone(),
                    user_id: user_id.clone(),
                    media_item_id: item.id.clone(),
                    job_id: None,
                    device_id: None,
                    device_label: Some("test".to_owned()),
                    requested_session_id: None,
                    tier_name: "720p".to_owned(),
                    width: 1280,
                    height: 720,
                    video_bitrate_kbps: 2800,
                    container: "mp4".to_owned(),
                    video_codec: "h264".to_owned(),
                    audio_codec: "aac".to_owned(),
                    subtitle_track_id: None,
                    hdr: false,
                    delivered_mode: "sdr".to_owned(),
                    rendition_hash: "hash".to_owned(),
                    estimated_bytes: 4,
                    created_at: created,
                    expires_at: created + 86_400,
                },
            )
            .await
            .expect("store download row");
            mariner_core::models::download::mark_ready(
                &db.handle,
                &download_id,
                &download_file.to_string_lossy(),
                4,
                created,
                created + 86_400,
            )
            .await
            .expect("mark download ready");
        }

        let app = router().with_state(state);
        let res = app
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri(format!("/api/v1/libraries/{}", lib.id))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NO_CONTENT);

        for query in [
            "SELECT COUNT(*) FROM media_items",
            "SELECT COUNT(*) FROM trickplay_data",
            "SELECT COUNT(*) FROM subtitles",
            "SELECT COUNT(*) FROM downloads",
        ] {
            let count: (i64,) = sqlx::query_as(query).fetch_one(&db.pool).await.unwrap();
            assert_eq!(
                count.0, 0,
                "{query} must be empty after deleting the library"
            );
        }

        // The per-item cache dirs and the download files are removed by the
        // background cleanup task — poll briefly, the 204 already returned.
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            let all_gone = item_ids.iter().all(|id| {
                !trickplay_dir.path().join(id.to_string()).exists()
                    && !subtitle_dir.path().join(id.to_string()).exists()
            }) && download_dir
                .path()
                .read_dir()
                .expect("read download dir")
                .next()
                .is_none();
            if all_gone {
                break;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "per-item cache dirs + download files should be cleaned up (background task)"
            );
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    }

    #[tokio::test]
    async fn delete_missing_library_returns_404() {
        let (state, token, _db) = authenticated_test_state().await;
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri("/api/v1/libraries/00000000-0000-4000-8000-000000000000")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn detect_folders_static_route_wins_over_param() {
        let (state, token, _db) = authenticated_test_state().await;
        let app = router().with_state(state);

        // Must hit the static detect-folders handler (200 + array), never the
        // `:id` handler, which would 404/422 on "detect-folders".
        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/libraries/detect-folders")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert!(body.is_array(), "expected an array of detected folders");
    }

    #[tokio::test]
    async fn detect_folders_requires_admin_403() {
        let db = test_db().await;
        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
        let token = standard_user_token(&state).await;
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/libraries/detect-folders")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn update_library_trickplay_toggle_flips_the_row() {
        let db = test_db().await;
        let created = seed_library(&db.handle, "TrickplayLib", LibraryType::Movie).await;
        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
        let token = state
            .auth_service
            .create_session(
                state
                    .user_service
                    .register_first_admin("admin", "password", None)
                    .await
                    .unwrap()
                    .id,
            )
            .await
            .unwrap();
        let app = router().with_state(state);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/v1/libraries/{}", created.id))
                    .header("content-type", "application/json")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::from(r#"{"trickplay_enabled":false}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["trickplay_enabled"], false);

        // Without the field the value is untouched.
        let res = app
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/v1/libraries/{}", created.id))
                    .header("content-type", "application/json")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::from(r#"{"name":"Renamed"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        let body = body_json(res).await;
        assert_eq!(body["trickplay_enabled"], false, "toggle preserved");
        assert_eq!(body["name"], "Renamed");
    }

    #[tokio::test]
    async fn scan_schedule_round_trip_and_validation() {
        let db = test_db().await;
        let created = seed_library(&db.handle, "ScheduledLib", LibraryType::Movie).await;
        let mut state =
            crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
        let admin = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .unwrap();
        let token = state.auth_service.create_session(admin.id).await.unwrap();
        state = state.with_schedule_service(
            mariner_core::services::ScheduleService::new(db.pool.clone())
                .with_write_actor(db.handle.clone()),
        );
        let app = router().with_state(state);
        let lib_id = created.id.to_string();

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/v1/libraries/{lib_id}/schedule"))
                    .header("content-type", "application/json")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::from(r#"{"interval_minutes":5,"enabled":true}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/v1/libraries/{lib_id}/schedule"))
                    .header("content-type", "application/json")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::from(r#"{"interval_minutes":60,"enabled":true}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["interval_minutes"], 60);
        assert_eq!(body["library_id"], lib_id);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/libraries/{lib_id}/schedule"))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/scan-schedules")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(body_json(res).await.as_array().unwrap().len(), 1);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri(format!("/api/v1/libraries/{lib_id}/schedule"))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NO_CONTENT);
        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/libraries/{lib_id}/schedule"))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
    }

    // Grant enforcement (default-deny library access).
    #[tokio::test]
    async fn standard_user_library_listing_is_scoped_to_grants() {
        let db = test_db().await;
        let granted = seed_library(&db.handle, "Granted", LibraryType::Movie).await;
        let _hidden = seed_library(&db.handle, "Hidden", LibraryType::Tv).await;

        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
        let user = state
            .user_service
            .create_user("viewer", "password", None, false)
            .await
            .expect("create standard user");
        state
            .user_service
            .grant_library(user.id.clone(), granted.id.clone())
            .await
            .expect("grant library");
        let token = state
            .auth_service
            .create_session(user.id)
            .await
            .expect("create session");
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/libraries")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        let libs = body.as_array().unwrap();
        assert_eq!(libs.len(), 1, "only the granted library is visible");
        assert_eq!(libs[0]["id"], granted.id.to_string());
    }

    #[tokio::test]
    async fn standard_user_without_grant_gets_404_on_every_library_surface() {
        let db = test_db().await;
        let lib = seed_library(&db.handle, "Movies", LibraryType::Movie).await;
        let item = seed_item(&db.handle, lib.id.clone(), "/movies/secret.mkv", 1_000_000).await;

        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
        let user = state
            .user_service
            .create_user("viewer", "password", None, false)
            .await
            .expect("create standard user");
        let token = state
            .auth_service
            .create_session(user.id)
            .await
            .expect("create session");
        // Full router — `/api/v1/items/:id` lives outside the libraries router.
        let app = crate::create_router(state, vec![]);

        // Every content surface reports the same 404 as a missing resource —
        // the ungranted user must not even learn the library/item exists.
        for uri in [
            format!("/api/v1/libraries/{}", lib.id),
            format!("/api/v1/libraries/{}/items", lib.id),
            format!("/api/v1/libraries/{}/movies", lib.id),
            format!("/api/v1/items/{}", item.id),
        ] {
            let res = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(&uri)
                        .header("cookie", format!("mariner_session={token}"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(
                res.status(),
                StatusCode::NOT_FOUND,
                "expected 404 for {uri} without a grant"
            );
            let body = body_json(res).await;
            assert_eq!(body["code"], "not_found");
        }
    }

    #[tokio::test]
    async fn standard_user_with_grant_lists_and_reads_the_library() {
        let db = test_db().await;
        let lib = seed_library(&db.handle, "Movies", LibraryType::Movie).await;
        let item = seed_item(&db.handle, lib.id.clone(), "/movies/visible.mkv", 1_000_000).await;
        seed_metadata(&db.handle, item.id.clone(), "Visible", Some(2020)).await;

        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
        let user = state
            .user_service
            .create_user("viewer", "password", None, false)
            .await
            .expect("create standard user");
        state
            .user_service
            .grant_library(user.id.clone(), lib.id.clone())
            .await
            .expect("grant library");
        let token = state
            .auth_service
            .create_session(user.id)
            .await
            .expect("create session");
        // Full router — `/api/v1/items/:id` lives outside the libraries router.
        let app = crate::create_router(state, vec![]);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/libraries/{}", lib.id))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/libraries/{}/items", lib.id))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["total"], 1);
        assert_eq!(body["items"][0]["item"]["title"], "Visible");

        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/items/{}", item.id))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(body_json(res).await["title"], "Visible");
    }

    async fn seed_episode(
        handle: &WriteActorHandle,
        library_id: LibraryId,
        season_id: SeasonId,
        title: &str,
        path: &str,
    ) -> ItemId {
        let t = now_secs();
        let ep = mariner_core::test_support::seed_media_item_with(
            handle,
            &library_id,
            path,
            mariner_core::test_support::SeedMediaItemOptions {
                size: 1_000,
                season_id: Some(season_id),
                episode_number: Some(1),
                ..Default::default()
            },
        )
        .await;
        mariner_core::test_support::insert_media_metadata(
            handle,
            &NewMediaMetadata::builder()
                .media_item_id(ep.id.clone())
                .title(title.to_owned())
                .year(Some(2024))
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("valid metadata"),
        )
        .await
        .expect("seed episode metadata");
        ep.id
    }

    /// TV-library browse must honor parental controls: a restricted kid must
    /// not see an above-max show on `/libraries/{id}/items`, exactly like the
    /// flat-item path. Admins are never restricted.
    #[tokio::test]
    async fn tv_browse_hides_restricted_shows_from_restricted_kids() {
        let (state, admin_token, _db) = authenticated_test_state().await;
        let tv_lib = seed_library(&_db.handle, "TV Shows", LibraryType::Tv).await;
        let tv_lib_id = tv_lib.id.clone();
        let shown = mariner_core::test_support::seed_tv_show(
            &_db.handle,
            &tv_lib_id,
            "PG Show",
            Some("PG"),
        )
        .await;
        let season = mariner_core::test_support::seed_tv_season(&_db.handle, &shown.id, 1).await;
        seed_episode(
            &_db.handle,
            tv_lib_id.clone(),
            season.id,
            "PG Pilot",
            "/tv/pg_show/s01e01.mkv",
        )
        .await;
        let hidden =
            mariner_core::test_support::seed_tv_show(&_db.handle, &tv_lib_id, "R Show", Some("R"))
                .await;
        let season = mariner_core::test_support::seed_tv_season(&_db.handle, &hidden.id, 1).await;
        seed_episode(
            &_db.handle,
            tv_lib_id.clone(),
            season.id,
            "R Pilot",
            "/tv/r_show/s01e01.mkv",
        )
        .await;

        let kid = state
            .user_service
            .create_user("kid", "kidpass1", None, false)
            .await
            .expect("create kid");
        state
            .user_service
            .update_user(kid.id.clone(), None, false, Some("PG-13"), None)
            .await
            .expect("set restriction");
        state
            .user_service
            .grant_library(kid.id.clone(), tv_lib_id.clone())
            .await
            .expect("grant library");
        let kid_token = state
            .auth_service
            .create_session(kid.id)
            .await
            .expect("kid session");
        let app = router().with_state(state);

        // A PG-13 kid sees only the PG show; the R show is invisible and
        // excluded from the total.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/libraries/{}/items", tv_lib_id))
                    .header("cookie", format!("mariner_session={kid_token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["total"], 1, "restricted show must not count");
        let items = body["items"].as_array().unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["kind"], "tv");
        assert_eq!(items[0]["show"]["title"], "PG Show");

        // Admins are never restricted — both shows surface.
        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/libraries/{}/items", tv_lib_id))
                    .header("cookie", format!("mariner_session={admin_token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["total"], 2);
    }
    #[tokio::test]
    async fn create_library_accepts_language_and_update_can_clear_it() {
        let (state, token, _db) = authenticated_test_state().await;
        let dir = tempfile::tempdir().expect("temp dir");
        let app = router().with_state(state);

        let body = serde_json::json!({
            "name": "Arabic TV",
            "type": "tv",
            "path": dir.path().to_string_lossy(),
            "language": "ar-SA"
        });
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/libraries")
                    .header("cookie", format!("mariner_session={token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::CREATED);
        let created = body_json(res).await;
        assert_eq!(created["language"], "ar");
        let id = created["id"].as_str().expect("library id").to_owned();

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/v1/libraries/{id}"))
                    .header("cookie", format!("mariner_session={token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"language":null}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let updated = body_json(res).await;
        assert!(
            updated["language"].is_null(),
            "null clears to inherit server default"
        );

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/libraries")
                    .header("cookie", format!("mariner_session={token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "name": "Inherited Language",
                            "type": "tv",
                            "path": dir.path().to_string_lossy(),
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::CREATED);
        let inherited = body_json(res).await;
        assert!(
            inherited["language"].is_null(),
            "omitted create language inherits the server fallback"
        );

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/libraries")
                    .header("cookie", format!("mariner_session={token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "name": "Bad Language",
                            "type": "tv",
                            "path": dir.path().to_string_lossy(),
                            "language": "klingon"
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    }
}
