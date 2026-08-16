//! Admin aggregate endpoints — duplicates, media health, and the manual
//! metadata-resolve flow (health page's needs-review / missing-metadata fix).
//!
//! Everything here is computed from real state on demand; nothing is stored
//! or fabricated.

use crate::error::ApiError;
use crate::middleware::{require_admin, AuthUser};
use crate::routes::dto::{
    DuplicateGroupResponse, HealthGroupResponse, HealthItemResponse, HealthReportResponse,
    LibraryPipelineStatusResponse, MetadataCandidateResponse, MetadataHealthGroupResponse,
    MetadataHealthItemResponse, MetadataProvidersResponse, MissingMetadataResponse,
    ProviderApplyRequest, ProviderSearchRequest,
};
use axum::extract::{Path, State};
use axum::routing::get;
use axum::{Json, Router};
use mariner_core::domain::ItemId;
use mariner_core::models::media_item;
use mariner_core::models::media_metadata;
use mariner_core::models::{tv_season, tv_show};
use mariner_core::services::{EnrichmentService, ServiceError};
use sqlx::SqlitePool;

/// Routes for `/api/v1/admin/*`.
pub fn router() -> Router<crate::AppState> {
    Router::new()
        .route("/api/v1/admin/duplicates", get(get_duplicates))
        .route("/api/v1/admin/health", get(get_health))
        .route(
            "/api/v1/admin/metadata/providers",
            get(get_metadata_providers),
        )
        .route(
            "/api/v1/admin/metadata/:item_id/search",
            axum::routing::post(search_metadata),
        )
        .route(
            "/api/v1/admin/metadata/:item_id/apply",
            axum::routing::post(apply_metadata),
        )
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
    State(pool): State<SqlitePool>,
    auth: AuthUser,
) -> Result<Json<Vec<DuplicateGroupResponse>>, ApiError> {
    require_admin(&auth)?;
    let groups = media_item::find_duplicate_groups(&pool, 100, 20).await?;
    Ok(Json(
        groups
            .into_iter()
            .map(|(group, items)| DuplicateGroupResponse::from_group_and_items(&group, &items))
            .collect(),
    ))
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
    State(pool): State<SqlitePool>,
    auth: AuthUser,
) -> Result<Json<HealthReportResponse>, ApiError> {
    require_admin(&auth)?;

    // True bucket totals — the capped row lists feed the UI but the counts
    // must reflect every row, not just the first 50. All reads are
    // independent, so they run concurrently (one pool round trip).
    let (
        missing_total,
        needs_review_total,
        missing_rows,
        needs_review_rows,
        item_meta_total,
        season_meta_total,
        show_meta_total,
        item_meta_rows,
        season_meta_rows,
        show_meta_rows,
        libraries,
    ) = tokio::join!(
        media_item::count_missing(&pool),
        media_metadata::count_needs_review(&pool),
        media_item::find_missing(&pool, 50),
        media_item::find_needs_review(&pool, 50),
        media_item::count_missing_metadata(&pool),
        tv_season::count_missing_metadata(&pool),
        tv_show::count_missing_metadata(&pool),
        media_item::find_missing_metadata(&pool, 50),
        tv_season::find_missing_metadata(&pool, 50),
        tv_show::find_missing_metadata(&pool, 50),
        mariner_core::models::library::find_all(&pool),
    );
    let missing_total = missing_total?;
    let needs_review_total = needs_review_total?;
    let missing_rows = missing_rows?;
    let needs_review_rows = needs_review_rows?;
    let item_meta_total = item_meta_total?;
    let season_meta_total = season_meta_total?;
    let show_meta_total = show_meta_total?;
    let item_meta_rows = item_meta_rows?;
    let season_meta_rows = season_meta_rows?;
    let show_meta_rows = show_meta_rows?;
    let libraries = libraries?;

    let missing = HealthGroupResponse::new(
        missing_total,
        missing_rows
            .iter()
            .map(|i| HealthItemResponse::from_item(i, "missing"))
            .collect(),
    );
    let needs_review = HealthGroupResponse::new(
        needs_review_total,
        needs_review_rows
            .iter()
            .map(|i| HealthItemResponse::from_item(i, "needs_review"))
            .collect(),
    );
    let missing_metadata = MissingMetadataResponse {
        items: MetadataHealthGroupResponse {
            count: item_meta_total,
            items: item_meta_rows
                .iter()
                .map(|i| MetadataHealthItemResponse {
                    id: i.id.to_string(),
                    title: i.path.clone(),
                })
                .collect(),
        },
        seasons: MetadataHealthGroupResponse {
            count: season_meta_total,
            items: season_meta_rows
                .iter()
                .map(|s| MetadataHealthItemResponse {
                    id: s.id.to_string(),
                    title: format!("{} — Season {}", s.show_title, s.season_number),
                })
                .collect(),
        },
        shows: MetadataHealthGroupResponse {
            count: show_meta_total,
            items: show_meta_rows
                .iter()
                .map(|s| MetadataHealthItemResponse {
                    id: s.id.to_string(),
                    title: s.title.clone(),
                })
                .collect(),
        },
    };

    let all_clear = missing.count == 0 && needs_review.count == 0;
    Ok(Json(HealthReportResponse::new(
        mariner_core::util::now_secs().unwrap_or(0),
        if all_clear
            && missing_metadata.items.count == 0
            && missing_metadata.seasons.count == 0
            && missing_metadata.shows.count == 0
        {
            "ok".to_owned()
        } else {
            "attention".to_owned()
        },
        missing,
        needs_review,
        missing_metadata,
        libraries
            .iter()
            .map(LibraryPipelineStatusResponse::from_library)
            .collect(),
    )))
}

/// The configured match providers (the manual-resolve modal's picker). Admin
/// only. Empty when no providers are configured.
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
    let names = match service {
        Some(service) => service.provider_names(),
        None => Vec::new(),
    };
    Ok(Json(MetadataProvidersResponse { names }))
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
            mariner_core::models::error::ModelError::InvalidFieldValue {
                field_name: "query".into(),
                message: "query must not be empty".into(),
            },
        ));
    }
    let candidates = service
        .search_provider_for_item(ItemId::parse_str(&item_id)?, &req.provider, &req.query)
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
            mariner_core::models::error::ModelError::InvalidFieldValue {
                field_name: "provider_id".into(),
                message: "provider_id must not be empty".into(),
            },
        ));
    }
    service
        .apply_provider_metadata(
            ItemId::parse_str(&item_id)?,
            &req.provider,
            &req.provider_id,
        )
        .await
        .map_err(|e| ApiError::from(ServiceError::from(e)))?;
    Ok(axum::http::StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use http_body_util::BodyExt;
    use mariner_core::test_support::seed_user;
    use tower::util::ServiceExt;

    async fn body_json(response: axum::response::Response) -> serde_json::Value {
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        serde_json::from_slice(&bytes).unwrap()
    }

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
        assert_eq!(body["needs_review"]["count"], 0);
        assert!(body["checked_at"].as_i64().is_some());
    }

    #[tokio::test]
    async fn health_counts_report_true_totals_beyond_the_fifty_item_cap() {
        use mariner_core::models::library::LibraryType;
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
}
