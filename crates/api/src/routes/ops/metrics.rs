//! Metrics endpoint — Prometheus text exposition, admin-only because it reveals
//! deployment shape. Not loopback-only: Mariner normally runs behind a reverse proxy.
//! Gauges are refreshed from live accessors on scrape; an absent source leaves a gauge unset.

use crate::error::ApiError;
use crate::middleware::{AuthUser, require_admin};
use axum::Router;
use axum::extract::State;
use axum::http::{HeaderValue, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;

/// Routes for the metrics resource.
pub fn router() -> Router<crate::AppState> {
    Router::new().route("/api/v1/metrics", get(get_metrics))
}

/// Prometheus text exposition (`text/plain; version=0.0.4`). Admin only.
#[utoipa::path(
    get,
    path = "/api/v1/metrics",
    tag = "system",
    responses(
        (status = 200, description = "Prometheus text exposition", body = String, content_type = "text/plain; version=0.0.4"),
        (status = 401, description = "Authentication required"),
        (status = 403, description = "Admin only"),
    )
)]
async fn get_metrics(
    State(state): State<crate::AppState>,
    auth: AuthUser,
) -> Result<Response, ApiError> {
    require_admin(&auth)?;

    let metrics = state.metrics.clone();

    // Gauges are read from their owners on scrape, so there is no second copy to drift.
    metrics.set_uptime_seconds(state.system_service.uptime_seconds());
    let pool_size = state.pool.size();
    let pool_idle = u32::try_from(state.pool.num_idle()).unwrap_or(pool_size);
    metrics.set_db_pool(pool_size, pool_idle);
    metrics.set_hls_active_sessions(state.hls_service.active_sessions());

    // A failed queue read leaves the last scrape's values instead of turning
    // the endpoint into a 500.
    if let Ok(summary) = state.queue_service.summary().await {
        metrics.set_job_queue_depth(summary.queued, summary.waiting, summary.running);
    }

    // /proc reads are tiny but blocking; keep them off the async workers.
    if let Ok(stats) =
        tokio::task::spawn_blocking(mariner_core::metrics::sample_process_stats).await
    {
        metrics.set_process_stats(stats);
    }

    let mut response = metrics.encode().into_response();
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static(mariner_core::metrics::TEXT_FORMAT),
    );
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_helpers::authenticated_test_state;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use http_body_util::BodyExt;
    use mariner_core::test_support::seed_user;
    use tower::util::ServiceExt;

    #[tokio::test]
    async fn metrics_is_admin_only() {
        let (state, token, db) = authenticated_test_state().await;
        let standard = seed_user(&db.handle, "standard", false).await;
        let standard_token = state
            .auth_service
            .create_session(standard.id)
            .await
            .unwrap();
        let app = router().with_state(state);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/metrics")
                    .header("cookie", format!("mariner_session={standard_token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/metrics")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/metrics")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(
            res.headers()[header::CONTENT_TYPE],
            "text/plain; version=0.0.4"
        );
    }

    #[tokio::test]
    async fn metrics_body_carries_the_known_metric_set() {
        let (state, token, _db) = authenticated_test_state().await;
        let app = router().with_state(state);

        let bytes = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/metrics")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap()
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes();
        let text = String::from_utf8(bytes.to_vec()).unwrap();

        for metric in [
            "mariner_build_info",
            "mariner_process_uptime_seconds",
            "mariner_db_pool_connections",
            "mariner_hls_active_sessions",
            "mariner_job_queue_depth",
        ] {
            assert!(text.contains(metric), "missing {metric} in:\n{text}");
        }
        assert!(text.contains("mariner_build_info{version=\""), "{text}");
    }
}
