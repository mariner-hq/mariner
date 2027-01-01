//! Media marker endpoints.
//!
//! `GET` returns markers in player precedence order (manual > detection >
//! embedded); `PUT` sets or clears manual overrides non-destructively.

use crate::error::ApiError;
use crate::middleware::{AuthUser, require_admin};
use crate::routes::dto::PageResponse;
use crate::routes::dto::{
    AnalyzeMarkersRequest, AnalyzeMarkersResponse, FailedMarkerAnalysisDto, MarkerStatusResponse,
    MarkersResponse, UpdateMarkersRequest,
};
use crate::routes::pagination::PaginationParams;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use mariner_core::LibraryType;
use mariner_core::parental::ContentRestriction;
use mariner_core::services::{
    ManualUpdate, MarkerAnalysisService, MarkerService, MarkerServiceError, MarkerTimes,
};
use mariner_core::{ItemId, LibraryId};

#[allow(unused_imports)]
use crate::error::ErrorBody;

/// Batch cap for one admin sweep pass (mirror `TRICKPLAY_PASS_BATCH`).
const MARKER_PASS_BATCH: usize = 500;

/// Register marker routes.
///
/// - `GET/PUT /api/v1/items/:id/markers` — read + manual overrides (phase 1).
/// - `GET /api/v1/libraries/:id/markers-status` — analysis pool + failed rows (2B).
/// - `POST /api/v1/admin/markers/analyze` — admin sweep trigger (2B).
pub fn router() -> Router<crate::AppState> {
    Router::new()
        .route(
            "/api/v1/items/:id/markers",
            get(get_markers).put(update_markers),
        )
        .route(
            "/api/v1/libraries/:id/markers-status",
            get(get_markers_status),
        )
        .route(
            "/api/v1/admin/markers/analyze",
            axum::routing::post(analyze_markers),
        )
}

/// `GET /api/v1/items/{id}/markers`
///
/// Returns all markers for the item (chapters, intro, credits) ordered by
/// player precedence per kind. Always 200 — an item with no markers returns
/// an empty list, which the player treats as "no skip button" (never a guess).
#[utoipa::path(
    get,
    path = "/api/v1/items/{item_id}/markers",
    params(("item_id" = String, Path, description = "Media item id")),
    responses(
        (status = 200, description = "Markers (possibly empty)", body = MarkersResponse),
        (status = 404, description = "Item not found", body = ErrorBody),
        (status = 422, description = "Invalid id", body = ErrorBody),
        (status = 503, description = "Markers not configured", body = ErrorBody),
    ),
    tag = "items"
)]
async fn get_markers(
    State(service): State<Option<MarkerService>>,
    State(analysis): State<Option<MarkerAnalysisService>>,
    Path(item_id): Path<String>,
    auth: AuthUser,
) -> Result<Json<MarkersResponse>, ApiError> {
    let service = service.ok_or_else(|| {
        ApiError::ServiceUnavailable(
            "skip intro/credits markers are not configured on this server".into(),
        )
    })?;
    let item_id = ItemId::parse_str(&item_id)?;

    // Gate on library access before the self-heal below, which must never
    // spawn whole-season analysis for an unseen library; denied reads get 404.
    service
        .assert_item_accessible(item_id.clone(), auth.is_admin(), &auth.id())
        .await?;

    // Parental gate applies to the caller's session, orthogonal to library access.
    let restriction = ContentRestriction::for_session(
        auth.is_admin(),
        auth.profile.max_content_rating.as_deref(),
        auth.pin_override_active,
    );
    mariner_core::services::parental::assert_item_viewable(
        service.pool(),
        restriction.as_ref(),
        item_id.clone(),
    )
    .await?;

    // Fire-and-forget enqueue through the single freshness predicate — the
    // trickplay on-demand model. Reads stay pure; no-op for movies and when
    // detection is disabled.
    let analysis_configured = analysis.is_some();
    if let Some(analysis) = analysis {
        let item = item_id.clone();
        tokio::spawn(async move {
            analysis.ensure_season_analyzed(item).await;
        });
    }

    let markers = service.get_markers(item_id.clone()).await?;
    // With detection disabled there is nothing to wait for; report terminal so the player stops polling.
    let state = if analysis_configured {
        service.analysis_status(&item_id).await
    } else {
        mariner_core::services::MarkerAnalysisState::Completed
    };
    Ok(Json(MarkersResponse::from_markers(&markers, state)))
}

/// `PUT /api/v1/items/{id}/markers`
///
/// Sets or clears manual intro/credits markers (admin only). `Some` replaces
/// the manual layer of that kind; `null` clears the manual layer only,
/// restoring the automatic (embedded/detection) markers. 204 on success.
#[utoipa::path(
    put,
    path = "/api/v1/items/{item_id}/markers",
    params(("item_id" = String, Path, description = "Media item id")),
    request_body = UpdateMarkersRequest,
    responses(
        (status = 204, description = "Markers updated"),
        (status = 401, description = "Authentication required"),
        (status = 403, description = "Admin only"),
        (status = 404, description = "Item not found", body = ErrorBody),
        (status = 422, description = "Invalid id or marker times", body = ErrorBody),
        (status = 503, description = "Markers not configured", body = ErrorBody),
    ),
    tag = "items"
)]
async fn update_markers(
    State(service): State<Option<MarkerService>>,
    Path(item_id): Path<String>,
    auth: AuthUser,
    Json(req): Json<UpdateMarkersRequest>,
) -> Result<StatusCode, ApiError> {
    require_admin(&auth)?;
    let service = service.ok_or_else(|| {
        ApiError::ServiceUnavailable(
            "skip intro/credits markers are not configured on this server".into(),
        )
    })?;
    let item_id = ItemId::parse_str(&item_id)?;
    // Resolve the phantom item first so the FK insert fails as a clean 404, not a 500.
    service
        .assert_item_accessible(item_id.clone(), auth.is_admin(), &auth.id())
        .await?;

    // Tri-state per kind: absent leaves untouched, null clears, times sets; a
    // single-kind PUT must never delete the other kind's manual markers.
    let intro = match req.intro {
        None => ManualUpdate::Leave,
        Some(None) => ManualUpdate::Clear,
        Some(Some(t)) => ManualUpdate::Set(MarkerTimes {
            start_seconds: t.start_seconds,
            end_seconds: t.end_seconds,
        }),
    };
    let credits = match req.credits {
        None => ManualUpdate::Leave,
        Some(None) => ManualUpdate::Clear,
        Some(Some(t)) => ManualUpdate::Set(MarkerTimes {
            start_seconds: t.start_seconds,
            end_seconds: t.end_seconds,
        }),
    };

    service
        .set_manual_markers(item_id, intro, credits)
        .await
        .map_err(|e| match e {
            MarkerServiceError::InvalidMarker(msg) => ApiError::UnprocessableEntity(msg),
            other => ApiError::from(other),
        })?;
    Ok(StatusCode::NO_CONTENT)
}

/// `GET /api/v1/libraries/{id}/markers-status`
///
/// Analysis pool counters + the failed (show, season) rows — the D-7
/// "surfaced for investigation" list (plan B.3.3, mirror trickplay-status).
/// Admin-only: the failed rows carry raw analysis errors (ffmpeg stderr,
/// file paths) — diagnostic detail for the admin who investigates them, so
/// the endpoint is gated like the other admin surfaces (H4).
#[utoipa::path(
    get,
    path = "/api/v1/libraries/{id}/markers-status",
    params(("id" = String, Path, description = "Library id"), PaginationParams),
    responses(
        (status = 200, description = "Marker analysis status", body = MarkerStatusResponse),
        (status = 400, description = "Malformed offset or limit", body = String, content_type = "text/plain"),
        (status = 401, description = "Authentication required"),
        (status = 403, description = "Admin only"),
        (status = 404, description = "Library not found", body = ErrorBody),
        (status = 422, description = "Invalid id", body = ErrorBody),
        (status = 503, description = "Marker analysis not configured", body = ErrorBody),
    ),
    tag = "libraries"
)]
async fn get_markers_status(
    State(state): State<crate::AppState>,
    State(analysis): State<Option<MarkerAnalysisService>>,
    auth: AuthUser,
    Path(id): Path<String>,
    Query(params): Query<PaginationParams>,
) -> Result<Json<MarkerStatusResponse>, ApiError> {
    // Admin-only diagnostic surface, same gate as the analyze trigger.
    require_admin(&auth)?;
    let library_id = LibraryId::parse_str(&id)?;
    state.library_service.find_by_id(library_id.clone()).await?;
    let analysis = analysis.ok_or_else(|| {
        ApiError::ServiceUnavailable("marker analysis is not configured on this server".into())
    })?;
    let page = mariner_core::PageWindow::from(params);
    let mariner_core::Page { items: rows, info } =
        analysis.failed_by_library(library_id, page).await?;
    let failed_seasons = rows.iter().map(FailedMarkerAnalysisDto::from_row).collect();
    Ok(Json(MarkerStatusResponse::from_parts(
        &analysis.status(),
        PageResponse::from_rows(failed_seasons, info),
    )))
}

/// `POST /api/v1/admin/markers/analyze`
///
/// Admin sweep: enqueue every candidate season missing fresh analysis through
/// the single freshness predicate (D-10), scoped to one library or all TV
/// libraries. `force_failed: true` resets the retry gate of failed seasons
/// (the only way past the hard ceiling, D-7). Mirrors `/admin/trickplay/generate`.
#[utoipa::path(
    post,
    path = "/api/v1/admin/markers/analyze",
    tag = "admin",
    responses(
        (status = 200, description = "Analysis pass accepted", body = AnalyzeMarkersResponse),
        (status = 401, description = "Authentication required"),
        (status = 403, description = "Admin only"),
        (status = 404, description = "Library not found", body = ErrorBody),
        (status = 422, description = "Invalid library id", body = ErrorBody),
        (status = 503, description = "Marker analysis not configured", body = ErrorBody),
    )
)]
async fn analyze_markers(
    State(state): State<crate::AppState>,
    State(analysis): State<Option<MarkerAnalysisService>>,
    auth: AuthUser,
    Json(req): Json<AnalyzeMarkersRequest>,
) -> Result<Json<AnalyzeMarkersResponse>, ApiError> {
    require_admin(&auth)?;
    let analysis = analysis.ok_or_else(|| {
        ApiError::ServiceUnavailable("marker analysis is not configured on this server".into())
    })?;
    let library_id = match req.library_id.as_deref() {
        Some(id) => Some(LibraryId::parse_str(id)?),
        None => None,
    };
    // Verify a scoped library exists (404/422 like the status endpoint).
    if let Some(ref lid) = library_id {
        state.library_service.find_by_id(lid.clone()).await?;
    }

    let (mut candidates, mut enqueued) = (0usize, 0usize);
    match library_id {
        Some(lid) => {
            let (c, e) = analysis
                .sweep_library(lid, req.force_failed, MARKER_PASS_BATCH)
                .await;
            candidates += c;
            enqueued += e;
        }
        None => {
            for lib in state.library_service.list_all(true, &auth.user.id).await? {
                if lib.library.r#type != LibraryType::Tv {
                    continue;
                }
                let (c, e) = analysis
                    .sweep_library(lib.library.id.clone(), req.force_failed, MARKER_PASS_BATCH)
                    .await;
                candidates += c;
                enqueued += e;
            }
        }
    }
    Ok(Json(AnalyzeMarkersResponse::from_sweep(
        req.library_id,
        candidates,
        enqueued,
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_helpers::authenticated_test_state;
    use crate::test_helpers::body_json;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use mariner_core::LibraryType;
    use mariner_core::technical_info;
    use mariner_core::test_support::{
        SeedMediaItemOptions, TestDb, seed_library, seed_media_item, seed_media_item_with,
    };
    use mariner_core::{ProbedChapter, ProbedTechnicalInfo};
    use tower::util::ServiceExt;

    /// A movie item in its own library (delegates to the shared seeder).
    async fn seed_item(db: &TestDb) -> String {
        let lib = seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;
        seed_media_item(&db.handle, &lib.id, "/movies/marked.mkv")
            .await
            .id
            .to_string()
    }

    #[tokio::test]
    async fn get_markers_returns_empty_for_an_unmarked_item() {
        let (state, token, db) = authenticated_test_state().await;
        let item_id = seed_item(&db).await;
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/items/{item_id}/markers"))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert!(body["markers"].as_array().unwrap().is_empty());
    }

    #[tokio::test]
    async fn get_markers_returns_embedded_chapters_after_probe() {
        let (state, token, db) = authenticated_test_state().await;
        let item_id = seed_item(&db).await;

        let probed = ProbedTechnicalInfo {
            container: Some("matroska".to_owned()),
            video_codec: Some("h264".to_owned()),
            duration_seconds: Some(3600.0),
            chapters: vec![
                ProbedChapter {
                    start_seconds: 0.0,
                    end_seconds: Some(93.0),
                    title: Some("Opening Credits".to_owned()),
                },
                ProbedChapter {
                    start_seconds: 93.0,
                    end_seconds: Some(3400.0),
                    title: Some("Main Feature".to_owned()),
                },
                ProbedChapter {
                    start_seconds: 3400.0,
                    end_seconds: Some(3600.0),
                    title: Some("End Credits".to_owned()),
                },
            ],
            ..ProbedTechnicalInfo::default()
        };
        technical_info::store_probe_result(
            &db.pool,
            &db.handle,
            mariner_core::ItemId::parse_str(&item_id).unwrap(),
            &probed,
        )
        .await
        .expect("store probe with chapters");

        let app = router().with_state(state);
        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/items/{item_id}/markers"))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        let markers = body["markers"].as_array().unwrap();
        // 3 chapters + 2 classified; intro/credits sort before chapters, then by start.
        assert_eq!(markers.len(), 5);
        assert_eq!(markers[0]["kind"], "intro");
        assert_eq!(markers[0]["start_seconds"], 0.0);
        assert_eq!(markers[0]["end_seconds"], 93.0);
        assert_eq!(markers[0]["source"], "embedded");
        assert_eq!(markers[0]["confidence"], 0.9);
        // Derived intro/credits rows carry no chapter title.
        assert_eq!(markers[0]["title"], serde_json::Value::Null);
        assert_eq!(markers[1]["kind"], "credits");
        assert_eq!(markers[1]["start_seconds"], 3400.0);
        assert_eq!(markers[1]["end_seconds"], 3600.0);
        assert_eq!(markers[2]["kind"], "chapter");
        assert_eq!(markers[2]["start_seconds"], 0.0);
        assert_eq!(markers[2]["title"], "Opening Credits");
        assert_eq!(markers[3]["title"], "Main Feature");
        assert_eq!(markers[4]["kind"], "chapter");
        assert_eq!(markers[4]["start_seconds"], 3400.0);
        assert_eq!(markers[4]["title"], "End Credits");
    }

    #[tokio::test]
    async fn put_sets_and_clears_manual_markers_non_destructively() {
        let (state, token, db) = authenticated_test_state().await;
        let item_id = seed_item(&db).await;

        // Seed an embedded intro to assert the manual layer hides but does not delete it.
        let probed = ProbedTechnicalInfo {
            container: Some("matroska".to_owned()),
            duration_seconds: Some(1800.0),
            chapters: vec![ProbedChapter {
                start_seconds: 0.0,
                end_seconds: Some(90.0),
                title: Some("Opening Credits".to_owned()),
            }],
            ..ProbedTechnicalInfo::default()
        };
        technical_info::store_probe_result(
            &db.pool,
            &db.handle,
            mariner_core::ItemId::parse_str(&item_id).unwrap(),
            &probed,
        )
        .await
        .expect("store probe");

        let app = router().with_state(state);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/v1/items/{item_id}/markers"))
                    .header("cookie", format!("mariner_session={token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"intro": {"start_seconds": 5, "end_seconds": 95}}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NO_CONTENT);

        // Manual intro takes precedence; the embedded one is still underneath.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/items/{item_id}/markers"))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let body = body_json(res).await;
        let markers = body["markers"].as_array().unwrap();
        assert_eq!(markers[0]["kind"], "intro");
        assert_eq!(markers[0]["source"], "manual");
        assert_eq!(markers[0]["start_seconds"], 5.0);
        assert_eq!(markers[0]["end_seconds"], 95.0);
        assert_eq!(markers[1]["source"], "embedded");

        // Clear the manual override: the embedded intro becomes visible again.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/v1/items/{item_id}/markers"))
                    .header("cookie", format!("mariner_session={token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"intro": null}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NO_CONTENT);

        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/items/{item_id}/markers"))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let body = body_json(res).await;
        let markers = body["markers"].as_array().unwrap();
        assert_eq!(markers[0]["source"], "embedded");
        assert_eq!(markers[0]["start_seconds"], 0.0);
    }

    #[tokio::test]
    async fn put_requires_admin() {
        let (state, _admin_token, db) = authenticated_test_state().await;
        let standard = mariner_core::test_support::seed_user(&db.handle, "standard", false).await;
        let standard_token = state
            .auth_service
            .create_session(standard.id)
            .await
            .expect("standard session");

        let item_id = seed_item(&db).await;
        let app = router().with_state(state);
        let res = app
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/v1/items/{item_id}/markers"))
                    .header("cookie", format!("mariner_session={standard_token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"intro": {"start_seconds": 0, "end_seconds": 10}}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
    }

    const LIB_ID: &str = "11111111-1111-4111-8111-111111111111";

    #[tokio::test]
    async fn put_single_kind_preserves_the_other_kind_manual_marker() {
        // Regression guard: the editor PUTs one kind at a time; before the
        // tri-state fix that silently cleared the other kind.
        let (state, token, db) = authenticated_test_state().await;
        let item_id = seed_item(&db).await;
        let app = router().with_state(state);

        let put = |body: &str| {
            app.clone().oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/v1/items/{item_id}/markers"))
                    .header("cookie", format!("mariner_session={token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_owned()))
                    .unwrap(),
            )
        };

        let res = put(r#"{"intro": {"start_seconds": 5, "end_seconds": 95}}"#)
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NO_CONTENT);
        // Then set manual credits — the intro must survive.
        let res = put(r#"{"credits": {"start_seconds": 1000, "end_seconds": 1100}}"#)
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NO_CONTENT);

        let body = body_json(
            app.clone()
                .oneshot(get_req(&item_id, &token))
                .await
                .unwrap(),
        )
        .await;
        let markers = body["markers"].as_array().unwrap();
        let manual_kinds: Vec<&str> = markers
            .iter()
            .filter(|m| m["source"] == "manual")
            .map(|m| m["kind"].as_str().unwrap())
            .collect();
        assert_eq!(
            manual_kinds,
            vec!["intro", "credits"],
            "both manual kinds must coexist"
        );

        // Clear ONLY the intro — the credits manual marker must survive.
        let res = put(r#"{"intro": null}"#).await.unwrap();
        assert_eq!(res.status(), StatusCode::NO_CONTENT);
        let body = body_json(
            app.clone()
                .oneshot(get_req(&item_id, &token))
                .await
                .unwrap(),
        )
        .await;
        let markers = body["markers"].as_array().unwrap();
        let manual_kinds: Vec<&str> = markers
            .iter()
            .filter(|m| m["source"] == "manual")
            .map(|m| m["kind"].as_str().unwrap())
            .collect();
        assert_eq!(
            manual_kinds,
            vec!["credits"],
            "clearing one kind must not clear the other"
        );

        // An empty body touches nothing.
        let res = put(r#"{}"#).await.unwrap();
        assert_eq!(res.status(), StatusCode::NO_CONTENT);
        let body = body_json(app.oneshot(get_req(&item_id, &token)).await.unwrap()).await;
        let markers = body["markers"].as_array().unwrap();
        let manual_kinds: Vec<&str> = markers
            .iter()
            .filter(|m| m["source"] == "manual")
            .map(|m| m["kind"].as_str().unwrap())
            .collect();
        assert_eq!(manual_kinds, vec!["credits"]);
    }

    #[tokio::test]
    async fn put_unknown_item_returns_404() {
        let (state, token, _db) = authenticated_test_state().await;
        let ghost = mariner_core::ItemId::new().to_string();
        let app = router().with_state(state);
        let res = app
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/v1/items/{ghost}/markers"))
                    .header("cookie", format!("mariner_session={token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"intro": {"start_seconds": 0, "end_seconds": 10}}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn get_markers_404s_for_unknown_item_and_hidden_libraries() {
        let (state, _admin_token, db) = authenticated_test_state().await;
        // An ungranted user gets the same 404 as a missing item, with no
        // existence oracle and no self-heal for an unseen item.
        let standard = mariner_core::test_support::seed_user(&db.handle, "standard", false).await;
        let standard_token = state
            .auth_service
            .create_session(standard.id)
            .await
            .expect("standard session");
        let item_id = seed_item(&db).await;

        let app = router().with_state(state);

        // Unknown item → 404.
        let ghost = mariner_core::ItemId::new().to_string();
        let res = app
            .clone()
            .oneshot(get_req(&ghost, &standard_token))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);

        // Existing item, but the caller has no grant to its library → 404.
        let res = app
            .oneshot(get_req(&item_id, &standard_token))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
    }

    fn get_req(item_id: &str, token: &str) -> Request<Body> {
        Request::builder()
            .uri(format!("/api/v1/items/{item_id}/markers"))
            .header("cookie", format!("mariner_session={token}"))
            .body(Body::empty())
            .unwrap()
    }

    #[tokio::test]
    async fn markers_status_requires_authentication() {
        let (state, _token, _db) = authenticated_test_state().await;
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/libraries/{LIB_ID}/markers-status"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn markers_status_resolves_library_before_reporting_unconfigured() {
        let (state, token, db) = authenticated_test_state().await;
        let lib = seed_library(&db.handle, "Movies", LibraryType::Movie, "/media/movies").await;
        let app = router().with_state(state);

        // Known library, no analysis pool in this test state → 503.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/libraries/{}/markers-status", lib.id))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::SERVICE_UNAVAILABLE);

        // Unknown library id resolves to 404 before the pool check.
        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/libraries/{LIB_ID}/markers-status"))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn markers_status_invalid_id_returns_422() {
        let (state, token, _db) = authenticated_test_state().await;
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/libraries/not-a-uuid/markers-status")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    }

    #[tokio::test]
    async fn markers_status_returns_failed_rows_and_is_200_for_every_library() {
        // Regression for the 500 caused by selecting `tv_shows.name`: a TV
        // library with a failed analysis must return the failed row, and a
        // non-TV library must return an empty list, both with 200.
        use mariner_core::services::MarkerAnalysisService;
        use mariner_core::{tv_season, tv_show};

        let (mut state, token, db) = authenticated_test_state().await;
        let tv = seed_library(&db.handle, "TV", LibraryType::Tv, "/media/tv").await;
        let movies = seed_library(&db.handle, "Movies", LibraryType::Movie, "/media/movies").await;
        db.handle
            .scaffold_tv_hierarchy(
                tv.id.clone(),
                (1..=21)
                    .map(|number| {
                        (
                            "Failing Show".to_string(),
                            number,
                            "Failing Show".to_string(),
                        )
                    })
                    .collect(),
            )
            .await
            .expect("scaffold show + season");
        let show = tv_show::find_by_library_id(&db.pool, tv.id.clone())
            .await
            .expect("find shows")
            .into_iter()
            .next()
            .expect("one show");
        let seasons = tv_season::find_by_show_id(&db.pool, show.id.clone())
            .await
            .expect("find seasons");
        for season in seasons {
            mariner_core::models::marker_analysis::mark_failed(
                &db.handle,
                &show.id,
                season.id,
                "hash".into(),
                1,
                3,
                "ffmpeg failed".into(),
            )
            .await
            .expect("mark failed");
        }

        let svc = MarkerAnalysisService::new(
            db.pool.clone(),
            db.handle.clone(),
            1,
            mariner_core::services::AnalysisSettings {
                intro_window_seconds: 300,
                credits_window_seconds: 300,
                intro_window_fraction: 0.5,
                credits_window_fraction: 0.5,
                min_episodes_for_detection: 3,
                consensus_ratio: 0.6,
                fingerprint_tolerance: 8,
                min_season_coverage: 0.5,
                max_analysis_attempts: 5,
                analysis_backoff_base_seconds: 3600,
            },
            mariner_core::services::StructuralConfig::default(),
        );
        state = state.with_marker_analysis(svc);
        let app = router().with_state(state);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/libraries/{}/markers-status", tv.id))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        let failed = body["failed_seasons"]
            .as_array()
            .expect("failed_seasons array");
        assert_eq!(failed.len(), 20);
        assert_eq!(failed[0]["show_title"], "Failing Show");
        assert!(failed.iter().all(|row| row["season_number"].is_number()));
        assert_eq!(failed[0]["last_error"], "ffmpeg failed");
        assert_eq!(body["limit"], 20);
        assert_eq!(body["has_more"], true);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/api/v1/libraries/{}/markers-status?limit=999&offset=21",
                        tv.id
                    ))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let page = body_json(res).await;
        assert_eq!(page["failed_seasons"], serde_json::json!([]));
        assert_eq!(page["limit"], 100);
        assert_eq!(page["offset"], 21);
        assert_eq!(page["has_more"], false);

        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/libraries/{}/markers-status", movies.id))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert!(
            body["failed_seasons"]
                .as_array()
                .expect("failed_seasons array")
                .is_empty()
        );
    }

    #[tokio::test]
    async fn analyze_markers_requires_admin() {
        let (state, _admin_token, db) = authenticated_test_state().await;
        let standard = mariner_core::test_support::seed_user(&db.handle, "standard", false).await;
        let standard_token = state
            .auth_service
            .create_session(standard.id)
            .await
            .expect("standard session");
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/admin/markers/analyze")
                    .header("cookie", format!("mariner_session={standard_token}"))
                    .header("content-type", "application/json")
                    .body(Body::from("{}"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn analyze_markers_sweeps_eligible_seasons() {
        use mariner_core::ProbedTechnicalInfo;
        use mariner_core::services::MarkerAnalysisService;
        use mariner_core::{tv_season, tv_show};

        let (mut state, token, db) = authenticated_test_state().await;

        // A TV library with one show/season and 3 probed episodes — the detection floor.
        let lib = seed_library(&db.handle, "TV", LibraryType::Tv, "/media/tv").await;
        db.handle
            .scaffold_tv_hierarchy(
                lib.id.clone(),
                vec![("Sweep Show".to_string(), 1, "Sweep Show".to_string())],
            )
            .await
            .expect("scaffold show + season");
        let show = tv_show::find_by_library_id(&db.pool, lib.id.clone())
            .await
            .expect("find shows")
            .into_iter()
            .next()
            .expect("one show");
        let season = tv_season::find_by_show_id(&db.pool, show.id.clone())
            .await
            .expect("find seasons")
            .into_iter()
            .next()
            .expect("one season");
        for ep in 1..=3 {
            let item = seed_media_item_with(
                &db.handle,
                &lib.id,
                &format!("/media/tv/s{ep}.mkv"),
                SeedMediaItemOptions {
                    season_id: Some(season.id.clone()),
                    episode_number: Some(ep),
                    ..SeedMediaItemOptions::default()
                },
            )
            .await;
            technical_info::store_probe_result(
                &db.pool,
                &db.handle,
                item.id,
                &ProbedTechnicalInfo {
                    container: Some("matroska".to_owned()),
                    duration_seconds: Some(2400.0),
                    ..ProbedTechnicalInfo::default()
                },
            )
            .await
            .expect("probe episode");
        }

        // Attach a real analysis service with 1 worker; the enqueued task fails
        // extraction in the background, so the response stays deterministic.
        let svc = MarkerAnalysisService::new(
            db.pool.clone(),
            db.handle.clone(),
            1,
            mariner_core::services::AnalysisSettings {
                intro_window_seconds: 300,
                credits_window_seconds: 300,
                intro_window_fraction: 0.5,
                credits_window_fraction: 0.5,
                min_episodes_for_detection: 3,
                consensus_ratio: 0.6,
                fingerprint_tolerance: 8,
                min_season_coverage: 0.5,
                max_analysis_attempts: 5,
                analysis_backoff_base_seconds: 3600,
            },
            mariner_core::services::StructuralConfig::default(),
        );
        let queue = mariner_core::test_support::start_test_queue_with_kinds(
            &db,
            &[mariner_core::services::MARKER_ANALYSIS_JOB_KIND],
        )
        .await;
        let svc = svc.with_queue(queue).with_max_concurrent(1);
        state = state.with_marker_analysis(svc);

        let app = router().with_state(state);
        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/admin/markers/analyze")
                    .header("cookie", format!("mariner_session={token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(format!(
                        r#"{{"library_id": "{lib_id}"}}"#,
                        lib_id = lib.id
                    )))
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
    async fn get_markers_self_heals_unanalyzed_seasons() {
        // Trickplay parity: the first GET for an unanalyzed season enqueues
        // analysis and reports a polling state; later reads are terminal.
        use mariner_core::ProbedTechnicalInfo;
        use mariner_core::services::MarkerAnalysisService;
        use mariner_core::{tv_season, tv_show};

        let (mut state, token, db) = authenticated_test_state().await;

        let lib = seed_library(&db.handle, "TV", LibraryType::Tv, "/media/tv").await;
        db.handle
            .scaffold_tv_hierarchy(
                lib.id.clone(),
                vec![(
                    "Self-Heal Show".to_string(),
                    1,
                    "Self-Heal Show".to_string(),
                )],
            )
            .await
            .expect("scaffold show + season");
        let show = tv_show::find_by_library_id(&db.pool, lib.id.clone())
            .await
            .expect("find shows")
            .into_iter()
            .next()
            .expect("one show");
        let season = tv_season::find_by_show_id(&db.pool, show.id.clone())
            .await
            .expect("find seasons")
            .into_iter()
            .next()
            .expect("one season");
        let mut episode_ids = Vec::new();
        for ep in 1..=3 {
            let item = seed_media_item_with(
                &db.handle,
                &lib.id,
                &format!("/media/tv/s{ep}.mkv"),
                SeedMediaItemOptions {
                    season_id: Some(season.id.clone()),
                    episode_number: Some(ep),
                    ..SeedMediaItemOptions::default()
                },
            )
            .await;
            technical_info::store_probe_result(
                &db.pool,
                &db.handle,
                item.id.clone(),
                &ProbedTechnicalInfo {
                    container: Some("matroska".to_owned()),
                    duration_seconds: Some(2400.0),
                    ..ProbedTechnicalInfo::default()
                },
            )
            .await
            .expect("probe episode");
            episode_ids.push(item.id);
        }

        // Attach a real analysis service with 1 worker; extraction errors
        // degrade per-episode, so `analyze_season` still completes.
        let svc = MarkerAnalysisService::new(
            db.pool.clone(),
            db.handle.clone(),
            1,
            mariner_core::services::AnalysisSettings {
                intro_window_seconds: 300,
                credits_window_seconds: 300,
                intro_window_fraction: 0.5,
                credits_window_fraction: 0.5,
                min_episodes_for_detection: 3,
                consensus_ratio: 0.6,
                fingerprint_tolerance: 8,
                min_season_coverage: 0.5,
                max_analysis_attempts: 5,
                analysis_backoff_base_seconds: 3600,
            },
            mariner_core::services::StructuralConfig::default(),
        );
        // The real descriptor, so the background job resolves the row terminally.
        let queue = mariner_core::test_support::start_test_queue(
            &db,
            vec![mariner_core::services::marker_analysis_job(svc.clone())],
        )
        .await;
        let svc = svc.with_queue(queue).with_max_concurrent(1);
        state = state.with_marker_analysis(svc);

        let app = router().with_state(state);
        let item_id = episode_ids[0].clone();

        // First read self-heals the missing analysis row and reports a polling state.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/items/{item_id}/markers"))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["markers"].as_array().map(|a| a.len()), Some(0));
        let status = body["analysis_status"].as_str().unwrap_or("");
        assert!(
            status == "absent" || status == "pending",
            "expected a polling state on first read, got {status}"
        );

        // Wait (bounded) for the background task to complete the season.
        let mut done = false;
        for _ in 0..50 {
            if let Ok(Some(row)) =
                mariner_core::models::marker_analysis::find_by_season(&db.pool, season.id.clone())
                    .await
                && row.status == mariner_core::AnalysisStatus::Completed
            {
                done = true;
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        assert!(done, "analysis should complete in the background");

        // Subsequent read: terminal state — the player stops polling.
        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/items/{item_id}/markers"))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let body = body_json(res).await;
        assert_eq!(body["analysis_status"].as_str(), Some("completed"));
    }

    #[tokio::test]
    async fn analyze_markers_unconfigured_returns_503() {
        let (state, token, _db) = authenticated_test_state().await;
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/admin/markers/analyze")
                    .header("cookie", format!("mariner_session={token}"))
                    .header("content-type", "application/json")
                    .body(Body::from("{}"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::SERVICE_UNAVAILABLE);
    }

    #[tokio::test]
    async fn put_validates_marker_times() {
        let (state, token, db) = authenticated_test_state().await;
        let item_id = seed_item(&db).await;

        // Give the item a probed duration so the duration check has teeth.
        let probed = ProbedTechnicalInfo {
            container: Some("matroska".to_owned()),
            duration_seconds: Some(600.0),
            ..ProbedTechnicalInfo::default()
        };
        technical_info::store_probe_result(
            &db.pool,
            &db.handle,
            mariner_core::ItemId::parse_str(&item_id).unwrap(),
            &probed,
        )
        .await
        .expect("store probe");

        let app = router().with_state(state);

        // end <= start → 422.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/v1/items/{item_id}/markers"))
                    .header("cookie", format!("mariner_session={token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"intro": {"start_seconds": 100, "end_seconds": 10}}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);

        // end beyond the probed duration → 422.
        let res = app
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/v1/items/{item_id}/markers"))
                    .header("cookie", format!("mariner_session={token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"credits": {"start_seconds": 10, "end_seconds": 99999}}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    }
}
