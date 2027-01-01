//! Bulk/async enrichment endpoints: enqueue a job, preview an apply, and page
//! the unified pending list. Every route is admin-only; the queue itself is
//! never exposed to clients.

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;

use crate::error::ApiError;
use crate::middleware::{AuthUser, require_admin};
use crate::routes::dto::{
    BulkEnrichmentRequest, EnrichmentAcceptedResponse, EnrichmentPreviewRequest,
    EnrichmentPreviewRowResponse, PendingEnrichmentPageResponse,
};
use crate::routes::ops::admin::validate_provider_id_shape;
use mariner_core::LibraryId;
use mariner_core::services::{
    EnrichmentJobConfig, EnrichmentJobTarget, EnrichmentService, PendingBucket, PendingKind,
    PendingMetadataFilter, ServiceError,
};

// Used in #[utoipa::path] — not referenced in non-macro Rust code.
#[allow(unused_imports)]
use crate::error::ErrorBody;

/// Routes for bulk/async metadata enrichment.
pub fn router() -> Router<crate::AppState> {
    Router::new()
        .route("/api/v1/admin/enrichment", post(enqueue_bulk))
        .route("/api/v1/admin/enrichment/preview", post(preview_apply))
        .route("/api/v1/admin/enrichment/pending", get(pending_page))
}

/// Enqueue one durable enrichment job (`auto` re-match or explicit `apply`).
///
/// The route calls the feature service, which owns enqueueing; the client never
/// talks to the job queue directly. Returns `202` with the job id
/// so the caller can watch `/admin/jobs/{id}` or the queue page.
#[utoipa::path(
    post,
    path = "/api/v1/admin/enrichment",
    request_body = BulkEnrichmentRequest,
    responses(
        (status = 202, description = "Enrichment job accepted", body = EnrichmentAcceptedResponse),
        (status = 401, description = "Authentication required"),
        (status = 403, description = "Admin only"),
        (status = 422, description = "Invalid targets, filter or mode", body = ErrorBody),
        (status = 503, description = "No metadata providers configured or queue unavailable", body = ErrorBody),
    ),
    tag = "enrichment"
)]
pub async fn enqueue_bulk(
    State(service): State<Option<EnrichmentService>>,
    auth: AuthUser,
    Json(req): Json<BulkEnrichmentRequest>,
) -> Result<(StatusCode, Json<EnrichmentAcceptedResponse>), ApiError> {
    require_admin(&auth)?;
    let service = service.ok_or_else(|| {
        ApiError::ServiceUnavailable("no metadata providers configured on this server".to_owned())
    })?;
    let config: EnrichmentJobConfig = req.into();
    validate_apply_provider_ids(&config.targets)?;
    let job_id = service
        .enqueue_bulk(config, Some(auth.id()))
        .await
        .map_err(|e| ApiError::from(ServiceError::from(e)))?;
    Ok((
        StatusCode::ACCEPTED,
        Json(EnrichmentAcceptedResponse {
            job_id: job_id.to_string(),
        }),
    ))
}

/// Synchronous apply preview: resolve each target's provider entry and return
/// what would be written, without writing it. At most 100 targets.
#[utoipa::path(
    post,
    path = "/api/v1/admin/enrichment/preview",
    request_body = EnrichmentPreviewRequest,
    responses(
        (status = 200, description = "Resolved preview rows", body = Vec<EnrichmentPreviewRowResponse>),
        (status = 401, description = "Authentication required"),
        (status = 403, description = "Admin only"),
        (status = 422, description = "Too many targets or a malformed provider id", body = ErrorBody),
        (status = 503, description = "No metadata providers configured", body = ErrorBody),
    ),
    tag = "enrichment"
)]
pub async fn preview_apply(
    State(service): State<Option<EnrichmentService>>,
    auth: AuthUser,
    Json(req): Json<EnrichmentPreviewRequest>,
) -> Result<Json<Vec<EnrichmentPreviewRowResponse>>, ApiError> {
    require_admin(&auth)?;
    let service = service.ok_or_else(|| {
        ApiError::ServiceUnavailable("no metadata providers configured on this server".to_owned())
    })?;
    let targets: Vec<EnrichmentJobTarget> = req.targets.iter().map(Into::into).collect();
    validate_apply_provider_ids(&targets)?;
    let rows = service
        .preview_apply(&targets)
        .await
        .map_err(|e| ApiError::from(ServiceError::from(e)))?;
    Ok(Json(
        rows.into_iter()
            .map(EnrichmentPreviewRowResponse::from_row)
            .collect(),
    ))
}

#[derive(Debug, Deserialize)]
pub struct PendingQuery {
    /// `"movie"` or `"tv"`.
    #[serde(rename = "type")]
    kind: Option<String>,
    library_id: Option<String>,
    /// `"missing"`, `"needs_review"`, `"fallback"` or `"unmatched"`.
    bucket: Option<String>,
    page: Option<u64>,
    /// Legacy bulk readers request all pending rows with zero.
    limit: Option<u64>,
}

/// One page of the unified pending metadata list. Items and TV-show rollups
/// share one definition of "pending"; vanished files are never included.
#[utoipa::path(
    get,
    path = "/api/v1/admin/enrichment/pending",
    params(
        ("type" = Option<String>, Query, description = "movie | tv"),
        ("library_id" = Option<String>, Query, description = "Restrict to one library"),
        ("bucket" = Option<String>, Query, description = "missing | needs_review | fallback | unmatched"),
        ("page" = Option<u64>, Query, description = "1-based page (default 1)"),
        ("limit" = Option<u64>, Query, description = "Page size (default 25, max 200); 0 = all"),
    ),
    responses(
        (status = 200, description = "Pending metadata page", body = PendingEnrichmentPageResponse),
        (status = 401, description = "Authentication required"),
        (status = 403, description = "Admin only"),
        (status = 422, description = "Unknown type, bucket or library id", body = ErrorBody),
        (status = 503, description = "No metadata providers configured", body = ErrorBody),
    ),
    tag = "enrichment"
)]
pub async fn pending_page(
    State(service): State<Option<EnrichmentService>>,
    auth: AuthUser,
    Query(query): Query<PendingQuery>,
) -> Result<Json<PendingEnrichmentPageResponse>, ApiError> {
    require_admin(&auth)?;
    let service = service.ok_or_else(|| {
        ApiError::ServiceUnavailable("no metadata providers configured on this server".to_owned())
    })?;
    let filter = parse_pending_filter(&query)?;
    let page = query.page.unwrap_or(1).max(1);
    let limit = query.limit.unwrap_or(25);
    let page_data = service
        .pending_page(filter, page, limit)
        .await
        .map_err(|e| ApiError::from(ServiceError::from(e)))?;
    Ok(Json(PendingEnrichmentPageResponse::from_page(&page_data)))
}

fn parse_pending_filter(query: &PendingQuery) -> Result<PendingMetadataFilter, ApiError> {
    let library_id = query
        .library_id
        .as_deref()
        .map(LibraryId::parse_str)
        .transpose()?;
    let kind = query
        .kind
        .as_deref()
        .map(|value| {
            PendingKind::parse(value).ok_or_else(|| {
                ApiError::UnprocessableEntity(format!("unknown pending type: {value}"))
            })
        })
        .transpose()?;
    let bucket = query
        .bucket
        .as_deref()
        .map(|value| {
            PendingBucket::parse(value).ok_or_else(|| {
                ApiError::UnprocessableEntity(format!("unknown pending bucket: {value}"))
            })
        })
        .transpose()?;
    Ok(PendingMetadataFilter {
        library_id,
        kind,
        bucket,
    })
}

/// The bulk path accepts a provider id just like the single apply route; keep
/// the same shape check so a malformed id is a 422 before any job is queued.
fn validate_apply_provider_ids(targets: &[EnrichmentJobTarget]) -> Result<(), ApiError> {
    for target in targets {
        if let Some(provider_id) = &target.provider_id
            && !validate_provider_id_shape(provider_id)
        {
            return Err(ApiError::UnprocessableEntity(
                "provider_id must be a single path-safe identifier".to_owned(),
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use mariner_core::events::EventBus;
    use mariner_core::test_support;
    use mariner_core::{Gateway, LibraryType, StubProvider};
    use std::sync::Arc;
    use tower::util::ServiceExt;

    async fn app_with_enrichment(
        db: &test_support::TestDb,
        enrichment: EnrichmentService,
    ) -> (axum::Router, String) {
        let state = crate::AppState::new(db.pool.clone(), None)
            .with_write_actor_all(&db.handle)
            .with_enrichment(enrichment);
        let admin = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .expect("register admin");
        let token = state
            .auth_service
            .create_session(admin.id)
            .await
            .expect("create session");
        (crate::routes::router().with_state(state), token)
    }

    fn empty_enrichment(db: &test_support::TestDb) -> EnrichmentService {
        EnrichmentService::new(
            db.pool.clone(),
            Gateway::new(),
            EventBus::new(),
            db.handle.clone(),
        )
    }

    async fn get_pending(
        app: axum::Router,
        token: &str,
        query: &str,
    ) -> (StatusCode, serde_json::Value) {
        let res = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/admin/enrichment/pending{query}"))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = res.status();
        let body = crate::test_helpers::body_json(res).await;
        (status, body)
    }

    #[tokio::test]
    async fn pending_lists_movies_and_shows_and_filters() {
        let db = test_support::test_db().await;
        let movies =
            test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "/movies").await;
        let tv = test_support::seed_library(&db.handle, "TV", LibraryType::Tv, "/tv").await;
        test_support::seed_media_item(&db.handle, &movies.id, "/movies/Pending.mkv").await;
        test_support::seed_tv_show(&db.handle, &tv.id, "Pending Show", None).await;

        let enrichment = empty_enrichment(&db);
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

        let (status, small) = get_pending(app.clone(), &token, "?limit=1").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(small["rows"].as_array().unwrap().len(), 1);
        assert_eq!(small["limit"], 1);
        let (_, all) = get_pending(app.clone(), &token, "?limit=0").await;
        assert_eq!(all["limit"], 0);
        assert_eq!(all["rows"].as_array().unwrap().len(), 2);
        let (_, max) = get_pending(app.clone(), &token, "?limit=999").await;
        assert_eq!(max["limit"], 200);
        let (status, body) = get_pending(app, &token, "").await;
        assert_eq!(body["limit"], 25);
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["total"], 2);
        assert_eq!(body["rows"].as_array().unwrap().len(), 2);
        let kinds: Vec<&str> = body["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["kind"].as_str().unwrap())
            .collect();
        assert!(kinds.contains(&"item"));
        assert!(kinds.contains(&"show"));
        let show = body["rows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["kind"] == "show")
            .expect("show row");
        assert_eq!(show["reason"], "missing poster");
    }

    #[tokio::test]
    async fn unmatched_queue_counts_presentable_items_and_shows_before_paging() {
        let db = test_support::test_db().await;
        let movies =
            test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "/movies").await;
        let tv = test_support::seed_library(&db.handle, "TV", LibraryType::Tv, "/tv").await;
        let item = test_support::seed_media_item(&db.handle, &movies.id, "/movies/Title.mkv").await;
        test_support::seed_media_metadata(&db.handle, &item.id, "Title").await;
        test_support::seed_media_item(&db.handle, &movies.id, "/movies/Hidden.mkv").await;
        test_support::seed_tv_show(&db.handle, &tv.id, "Show", None).await;
        let (app, token) = app_with_enrichment(&db, empty_enrichment(&db)).await;
        let (status, body) = get_pending(app.clone(), &token, "?bucket=unmatched&limit=1").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["total"], 2);
        assert_eq!(body["rows"].as_array().unwrap().len(), 1);
        let (_, second) = get_pending(app, &token, "?bucket=unmatched&limit=1&page=2").await;
        assert_eq!(second["rows"][0]["bucket"], "unmatched");
        assert_ne!(body["rows"][0]["kind"], second["rows"][0]["kind"]);
    }

    #[tokio::test]
    async fn pending_reports_matched_movie_missing_poster() {
        let db = test_support::test_db().await;
        let movies =
            test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "/movies").await;
        let item =
            test_support::seed_media_item(&db.handle, &movies.id, "/movies/The Deal.mp4").await;
        test_support::seed_media_metadata_with(
            &db.handle,
            &item.id,
            "The Deal",
            test_support::SeedMediaMetadata {
                provider: Some("tmdb".to_owned()),
                ..Default::default()
            },
        )
        .await;
        let (app, token) = app_with_enrichment(&db, empty_enrichment(&db)).await;

        let (status, body) = get_pending(app, &token, "?limit=0").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["total"], 1);
        let row = &body["rows"][0];
        assert_eq!(row["bucket"], "missing");
        assert_eq!(row["reason"], "missing poster");
    }

    #[tokio::test]
    async fn pending_rejects_an_unknown_bucket() {
        let db = test_support::test_db().await;
        let enrichment = empty_enrichment(&db);
        let (app, token) = app_with_enrichment(&db, enrichment).await;
        let (status, _body) = get_pending(app, &token, "?bucket=nope").await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    }

    #[tokio::test]
    async fn enqueue_bulk_accepts_a_job() {
        let db = test_support::test_db().await;
        let queue =
            test_support::start_test_queue_with_kinds(&db, &[mariner_core::services::JOB_KIND])
                .await;
        let enrichment = empty_enrichment(&db).with_queue(queue);
        let (app, token) = app_with_enrichment(&db, enrichment).await;

        let body = serde_json::json!({
            "mode": "auto",
            "targets": [{"kind": "item", "id": mariner_core::ItemId::new().to_string()}],
        });
        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/admin/enrichment")
                    .header("cookie", format!("mariner_session={token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::ACCEPTED);
        let body = crate::test_helpers::body_json(res).await;
        assert!(body["job_id"].as_str().is_some_and(|id| !id.is_empty()));
    }

    #[tokio::test]
    async fn single_item_enrich_returns_202_and_a_job_id() {
        let db = test_support::test_db().await;
        let movies =
            test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "/movies").await;
        let item =
            test_support::seed_media_item(&db.handle, &movies.id, "/movies/Pending.mkv").await;
        let queue =
            test_support::start_test_queue_with_kinds(&db, &[mariner_core::services::JOB_KIND])
                .await;
        let enrichment = empty_enrichment(&db).with_queue(queue);
        let (app, token) = app_with_enrichment(&db, enrichment).await;

        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1/items/{}/enrich", item.id))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::ACCEPTED);
        let body = crate::test_helpers::body_json(res).await;
        assert!(body["job_id"].as_str().is_some_and(|id| !id.is_empty()));
    }

    #[tokio::test]
    async fn show_enrich_returns_202_and_a_job_id() {
        let db = test_support::test_db().await;
        let tv = test_support::seed_library(&db.handle, "TV", LibraryType::Tv, "/tv").await;
        let show = test_support::seed_tv_show(&db.handle, &tv.id, "Pending Show", None).await;
        let queue =
            test_support::start_test_queue_with_kinds(&db, &[mariner_core::services::JOB_KIND])
                .await;
        let enrichment = empty_enrichment(&db).with_queue(queue);
        let (app, token) = app_with_enrichment(&db, enrichment).await;

        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1/shows/{}/enrich", show.id))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::ACCEPTED);
        let body = crate::test_helpers::body_json(res).await;
        assert!(body["job_id"].as_str().is_some_and(|id| !id.is_empty()));
    }

    #[tokio::test]
    async fn enrichment_routes_are_admin_only() {
        let db = test_support::test_db().await;
        let movies =
            test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "/movies").await;
        let item =
            test_support::seed_media_item(&db.handle, &movies.id, "/movies/Pending.mkv").await;
        let (state, token) =
            crate::test_helpers::standard_user_state(&db, &[movies.id], None).await;
        let app = crate::routes::router().with_state(state);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1/items/{}/enrich", item.id))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);

        let body = serde_json::json!({
            "mode": "auto",
            "targets": [{"kind": "item", "id": item.id.to_string()}],
        });
        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/admin/enrichment")
                    .header("cookie", format!("mariner_session={token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn malformed_provider_id_is_rejected_before_enqueue() {
        let db = test_support::test_db().await;
        let enrichment = empty_enrichment(&db);
        let (app, token) = app_with_enrichment(&db, enrichment).await;
        let target = serde_json::json!({
            "kind": "item",
            "id": mariner_core::ItemId::new().to_string(),
            "provider": "stub",
            "provider_id": "../x",
        });

        let enqueue = serde_json::json!({"mode": "apply", "targets": [target.clone()]});
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/admin/enrichment")
                    .header("cookie", format!("mariner_session={token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(enqueue.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);

        let preview = serde_json::json!({"targets": [target]});
        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/admin/enrichment/preview")
                    .header("cookie", format!("mariner_session={token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(preview.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    }

    #[tokio::test]
    async fn unknown_item_and_show_ids_are_404() {
        let db = test_support::test_db().await;
        let enrichment = empty_enrichment(&db);
        let (app, token) = app_with_enrichment(&db, enrichment).await;

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!(
                        "/api/v1/items/{}/enrich",
                        mariner_core::ItemId::new()
                    ))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);

        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!(
                        "/api/v1/shows/{}/enrich",
                        mariner_core::ShowId::new()
                    ))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn preview_returns_the_match_without_writing() {
        let db = test_support::test_db().await;
        let movies =
            test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "/movies").await;
        let item =
            test_support::seed_media_item(&db.handle, &movies.id, "/movies/Pending.mkv").await;
        let stub = Arc::new(StubProvider::new());
        let gateway = Gateway::new().with_match_providers(LibraryType::Movie, vec![stub]);
        let enrichment =
            EnrichmentService::new(db.pool.clone(), gateway, EventBus::new(), db.handle.clone());
        let (app, token) = app_with_enrichment(&db, enrichment).await;

        let body = serde_json::json!({
            "targets": [{
                "kind": "item",
                "id": item.id.to_string(),
                "provider": "stub",
                "provider_id": "stub-movie-example_title",
            }],
        });
        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/admin/enrichment/preview")
                    .header("cookie", format!("mariner_session={token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = crate::test_helpers::body_json(res).await;
        assert_eq!(body[0]["title"], "Example Title");
        assert!(body[0]["error"].is_null());
    }
}
