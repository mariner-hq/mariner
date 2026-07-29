//! Health-check endpoint — proves the HTTP server is wired and responding.

use axum::Json;
use serde::Serialize;
use utoipa::ToSchema;

// Used in #[utoipa::path] — not referenced in non-macro Rust code.
#[allow(unused_imports)]
use crate::error::ErrorBody;

/// Response body for the health-check endpoint.
#[derive(Debug, Serialize, ToSchema)]
pub struct HealthResponse {
    /// Always `"ok"` when the server is healthy.
    pub status: String,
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
    tag = "system"
)]
pub async fn health_check() -> Json<HealthResponse> {
    Json(HealthResponse {
        status: "ok".to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use axum::routing::get;
    use axum::Router;
    use http_body_util::BodyExt;
    use tower::util::ServiceExt;

    fn router() -> Router {
        Router::new().route("/health", get(health_check))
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
