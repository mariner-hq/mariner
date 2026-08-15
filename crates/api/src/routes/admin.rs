//! Admin aggregate endpoints — duplicates and media health.
//!
//! Everything here is computed from real state on demand; nothing is stored
//! or fabricated.

use crate::error::ApiError;
use crate::middleware::{require_admin, AuthUser};
use crate::routes::dto::{
    DuplicateGroupResponse, HealthGroupResponse, HealthItemResponse, HealthReportResponse,
    LibraryPipelineStatusResponse,
};
use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use mariner_core::models::media_item;
use mariner_core::models::media_metadata;
use sqlx::SqlitePool;

/// Routes for `/api/v1/admin/*`.
pub fn router() -> Router<crate::AppState> {
    Router::new()
        .route("/api/v1/admin/duplicates", get(get_duplicates))
        .route("/api/v1/admin/health", get(get_health))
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
    // must reflect every row, not just the first 50. All five reads are
    // independent, so they run concurrently (one pool round trip).
    let (missing_total, needs_review_total, missing_rows, needs_review_rows, libraries) = tokio::join!(
        media_item::count_missing(&pool),
        media_metadata::count_needs_review(&pool),
        media_item::find_missing(&pool, 50),
        media_item::find_needs_review(&pool, 50),
        mariner_core::models::library::find_all(&pool),
    );
    let missing_total = missing_total?;
    let needs_review_total = needs_review_total?;
    let missing_rows = missing_rows?;
    let needs_review_rows = needs_review_rows?;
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

    Ok(Json(HealthReportResponse::new(
        mariner_core::util::now_secs().unwrap_or(0),
        if missing.count == 0 && needs_review.count == 0 {
            "ok".to_owned()
        } else {
            "attention".to_owned()
        },
        missing,
        needs_review,
        libraries
            .iter()
            .map(LibraryPipelineStatusResponse::from_library)
            .collect(),
    )))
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
