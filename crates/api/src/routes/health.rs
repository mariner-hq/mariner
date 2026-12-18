//! Health-check endpoint — proves the HTTP server is wired and responding.

use crate::error::ApiError;
use crate::routes::dto::HealthResponse;
use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};

// Used in #[utoipa::path] — not referenced in non-macro Rust code.
#[allow(unused_imports)]
use crate::error::ErrorBody;

/// Routes for the system resource.
pub fn router() -> Router<crate::AppState> {
    Router::new()
        .route("/api/v1/health", get(health_check))
        .route("/api/v1/health/live", get(health_live))
        .route("/api/v1/health/ready", get(health_ready))
}

/// Returns a simple health-check response.
///
/// Used by monitoring tools and load balancers to verify the service is
/// running. No authentication required.
#[utoipa::path(
    get,
    path = "/api/v1/health",
    responses(
        (status = 200, description = "Service is healthy and accepting requests", body = HealthResponse),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "system",
    security(())
)]
pub async fn health_check() -> Json<HealthResponse> {
    Json(HealthResponse::healthy())
}

/// Liveness: the process is up and serving. No dependency checks.
#[utoipa::path(
    get,
    path = "/api/v1/health/live",
    responses(
        (status = 200, description = "Process is alive", body = HealthResponse),
    ),
    tag = "system",
    security(())
)]
pub async fn health_live() -> Json<HealthResponse> {
    Json(HealthResponse::healthy())
}

/// Readiness: the server can serve traffic. Checks the database and the
/// required external tools; a dependency failure is a 503 so orchestrators
/// stop routing here without killing the process.
#[utoipa::path(
    get,
    path = "/api/v1/health/ready",
    responses(
        (status = 200, description = "Service is ready", body = HealthResponse),
        (status = 503, description = "A required dependency is not ready", body = ErrorBody),
    ),
    tag = "system",
    security(())
)]
pub async fn health_ready(
    State(state): State<crate::AppState>,
) -> Result<Json<HealthResponse>, ApiError> {
    if state.shutdown.is_cancelled() {
        return Err(ApiError::ServiceUnavailable(
            "server is shutting down".into(),
        ));
    }
    if !state.write_health.is_healthy() {
        return Err(ApiError::ServiceUnavailable(
            "database writer is not ready".into(),
        ));
    }
    mariner_core::ping(&state.pool)
        .await
        .map_err(|e| ApiError::ServiceUnavailable(format!("database not ready: {e}")))?;
    // The binary checks `PATH` once at startup; readiness reports that cached verdict.
    if let Err(detail) = &state.external_tools {
        return Err(ApiError::ServiceUnavailable(detail.clone()));
    }
    Ok(Json(HealthResponse::healthy()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::Router;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use axum::routing::get;
    use http_body_util::BodyExt;
    use tower::util::ServiceExt;

    fn router() -> Router {
        Router::new().route("/health", get(health_check))
    }

    #[tokio::test]
    async fn live_and_ready_endpoints_report_ok() {
        let (state, _token, _db) = crate::test_helpers::authenticated_test_state().await;
        let app = super::router().with_state(state);

        for path in ["/api/v1/health/live", "/api/v1/health/ready"] {
            let res = app
                .clone()
                .oneshot(Request::builder().uri(path).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(res.status(), StatusCode::OK, "{path}");
        }
    }

    #[tokio::test]
    async fn readiness_reports_unhealthy_writer() {
        let (state, _token, db) = crate::test_helpers::authenticated_test_state().await;
        let health = state.write_health.clone();
        db.handle.shutdown();
        tokio::time::timeout(std::time::Duration::from_secs(2), async {
            while health.is_healthy() {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("writer exit must flip liveness");
        let app = super::router().with_state(state);
        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/health/ready")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::SERVICE_UNAVAILABLE);
    }

    #[tokio::test]
    async fn readiness_reports_shutdown_in_progress() {
        let (state, _token, _db) = crate::test_helpers::authenticated_test_state().await;
        let shutdown = tokio_util::sync::CancellationToken::new();
        let state = state.with_shutdown_token(shutdown.clone());
        shutdown.cancel();
        let app = super::router().with_state(state);
        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/health/ready")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::SERVICE_UNAVAILABLE);
    }

    #[tokio::test]
    async fn readiness_reports_missing_external_tools() {
        let (state, _token, _db) = crate::test_helpers::authenticated_test_state().await;
        let state = state.with_external_tools(Err(
            "missing required external tool(s) on PATH: ffmpeg".to_owned(),
        ));
        let app = super::router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/health/ready")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::SERVICE_UNAVAILABLE);
    }

    #[tokio::test]
    async fn health_check_returns_200() {
        let app = router();

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/health")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn health_check_body_has_ok_status() {
        let app = router();

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/health")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        let body = res.into_body().collect().await.unwrap().to_bytes();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();

        assert_eq!(json["status"], "ok");
    }
}
