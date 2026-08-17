//! Webhook configuration endpoints.
//!
//! Admin-only CRUD for webhook destinations. Each config pairs a URL with the
//! list of event names it wants delivered. Event names are not validated
//! against the current catalog — the catalog grows (party mode, presence),
//! and a config subscribed to a future event should keep working rather than
//! being rejected at creation time.

use crate::error::ApiError;
use crate::error::ErrorBody;
use crate::middleware::require_admin;
use crate::middleware::AuthUser;
use crate::routes::dto::{WebhookConfigResponse, WebhookConfigsResponse, WebhookTestResponse};
use axum::extract::{Path, State};
use axum::{Json, Router};
use mariner_core::domain::WebhookConfigId;
use mariner_core::services::WebhookService;
use serde::Deserialize;
use utoipa::ToSchema;

/// Routes for the webhooks resource.
pub fn router() -> Router<crate::AppState> {
    Router::new()
        .route(
            "/api/v1/webhooks",
            axum::routing::post(create_webhook).get(list_webhooks),
        )
        .route(
            "/api/v1/webhooks/:id",
            axum::routing::delete(delete_webhook),
        )
        .route(
            "/api/v1/webhooks/:id/test",
            axum::routing::post(test_webhook),
        )
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct CreateWebhookRequest {
    /// Destination URL (http/https only).
    url: String,
    /// Event names to subscribe to (e.g. `library.scanned`, `stream.started`).
    event_types: Vec<String>,
}

/// Create a webhook config (admin only).
#[utoipa::path(
    post,
    path = "/api/v1/webhooks",
    tag = "webhooks",
    request_body = CreateWebhookRequest,
    responses(
        (status = 200, description = "Webhook config created", body = WebhookConfigResponse),
        (status = 401, description = "Unauthorized", body = ErrorBody),
        (status = 403, description = "Forbidden — admin role required", body = ErrorBody),
        (status = 422, description = "Invalid url or empty event_types", body = ErrorBody),
    )
)]
async fn create_webhook(
    State(service): State<WebhookService>,
    auth: AuthUser,
    Json(req): Json<CreateWebhookRequest>,
) -> Result<Json<WebhookConfigResponse>, ApiError> {
    require_admin(&auth)?;
    let config = service
        .create(req.url, req.event_types, auth.user.id.clone())
        .await?;
    Ok(Json(WebhookConfigResponse::from_config(&config)))
}

/// List all webhook configs (admin only).
#[utoipa::path(
    get,
    path = "/api/v1/webhooks",
    tag = "webhooks",
    responses(
        (status = 200, description = "All webhook configs, newest first", body = WebhookConfigsResponse),
        (status = 401, description = "Unauthorized", body = ErrorBody),
        (status = 403, description = "Forbidden — admin role required", body = ErrorBody),
    )
)]
async fn list_webhooks(
    State(service): State<WebhookService>,
    auth: AuthUser,
) -> Result<Json<WebhookConfigsResponse>, ApiError> {
    require_admin(&auth)?;
    let configs = service.list().await?;
    Ok(Json(WebhookConfigsResponse::new(
        configs
            .iter()
            .map(WebhookConfigResponse::from_config)
            .collect(),
    )))
}

/// Delete a webhook config (admin only). Delivery stops immediately.
#[utoipa::path(
    delete,
    path = "/api/v1/webhooks/{id}",
    tag = "webhooks",
    params(
        ("id" = String, Path, description = "Webhook config ID"),
    ),
    responses(
        (status = 200, description = "Webhook config deleted"),
        (status = 401, description = "Unauthorized", body = ErrorBody),
        (status = 403, description = "Forbidden — admin role required", body = ErrorBody),
        (status = 404, description = "Webhook config not found", body = ErrorBody),
        (status = 422, description = "Invalid id", body = ErrorBody),
    )
)]
async fn delete_webhook(
    State(service): State<WebhookService>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    require_admin(&auth)?;
    service.delete(WebhookConfigId::parse_str(&id)?).await?;
    Ok(Json(serde_json::json!({ "deleted": true })))
}

/// Deliver a canned `webhook.test` payload to one config. Admin only.
///
/// A single POST through the same delivery path — no retries, no bus publish.
/// Always returns 200 with the delivery result; `delivered: false` carries
/// the failure reason so the UI can diagnose (a 5xx masking layer would hide
/// exactly the detail this diagnostic endpoint exists to surface).
#[utoipa::path(
    post,
    path = "/api/v1/webhooks/{id}/test",
    tag = "webhooks",
    params(
        ("id" = String, Path, description = "Webhook config ID"),
    ),
    responses(
        (status = 200, description = "Delivery result (delivered + failure reason)", body = WebhookTestResponse),
        (status = 404, description = "Webhook config not found", body = ErrorBody),
        (status = 422, description = "Invalid id", body = ErrorBody),
        (status = 401, description = "Unauthorized", body = ErrorBody),
        (status = 403, description = "Forbidden — admin role required", body = ErrorBody),
    )
)]
async fn test_webhook(
    State(service): State<WebhookService>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<Json<WebhookTestResponse>, ApiError> {
    require_admin(&auth)?;
    let result = service.send_test(WebhookConfigId::parse_str(&id)?).await?;
    Ok(Json(WebhookTestResponse::from_result(&result)))
}

#[cfg(test)]
mod webhook_test_tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use http_body_util::BodyExt;
    use tower::util::ServiceExt;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[tokio::test]
    async fn webhook_test_reports_delivered_on_success() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/hook"))
            .respond_with(ResponseTemplate::new(200))
            .expect(1)
            .mount(&server)
            .await;

        let (state, token, _db) = crate::test_helpers::authenticated_test_state().await;
        // Wiremock binds loopback — the delivery SSRF guard would refuse it.
        let state = state.with_ssrf_guard_disabled();
        let admin_id = state
            .user_service
            .list_users()
            .await
            .expect("list users")
            .into_iter()
            .find(|u| u.is_admin)
            .expect("admin exists")
            .id;
        let config = state
            .webhook_service
            .create(
                format!("{}/hook", server.uri()),
                vec!["library.scanned".to_owned()],
                admin_id,
            )
            .await
            .expect("create webhook");
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1/webhooks/{}/test", config.id))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body: serde_json::Value =
            serde_json::from_slice(&res.into_body().collect().await.unwrap().to_bytes()).unwrap();
        assert_eq!(body["delivered"], true);
    }

    #[tokio::test]
    async fn webhook_test_reports_failure_reason_on_delivery_failure() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(500))
            .mount(&server)
            .await;

        let (state, token, _db) = crate::test_helpers::authenticated_test_state().await;
        // Wiremock binds loopback — the delivery SSRF guard would refuse it.
        let state = state.with_ssrf_guard_disabled();
        let admin_id = state
            .user_service
            .list_users()
            .await
            .expect("list users")
            .into_iter()
            .find(|u| u.is_admin)
            .expect("admin exists")
            .id;
        let config = state
            .webhook_service
            .create(
                format!("{}/hook", server.uri()),
                vec!["library.scanned".to_owned()],
                admin_id,
            )
            .await
            .expect("create webhook");
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1/webhooks/{}/test", config.id))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body: serde_json::Value =
            serde_json::from_slice(&res.into_body().collect().await.unwrap().to_bytes()).unwrap();
        assert_eq!(body["delivered"], false);
        assert_eq!(
            body["reason"], "http 500",
            "the failure reason must reach the admin UI"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_helpers::body_json;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use serde_json::json;
    use tower::util::ServiceExt;

    use mariner_core::test_support::TestDb;

    async fn test_state_with_admin() -> (crate::AppState, String, TestDb) {
        let db = mariner_core::test_support::test_db().await;
        let user = mariner_core::test_support::seed_user(&db.handle, "admin", true).await;
        let session = mariner_core::test_support::seed_session(&db.handle, &user.id).await;
        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);

        (state, session.token, db)
    }

    fn test_app(state: crate::AppState) -> axum::Router {
        router().with_state(state)
    }

    fn auth_get(token: &str, uri: &str) -> axum::http::Request<Body> {
        Request::builder()
            .method("GET")
            .uri(uri)
            .header("cookie", format!("mariner_session={token}"))
            .body(Body::empty())
            .unwrap()
    }

    fn auth_post(token: &str, uri: &str, body: serde_json::Value) -> axum::http::Request<Body> {
        Request::builder()
            .method("POST")
            .uri(uri)
            .header("cookie", format!("mariner_session={token}"))
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap()
    }

    fn auth_delete(token: &str, uri: &str) -> axum::http::Request<Body> {
        Request::builder()
            .method("DELETE")
            .uri(uri)
            .header("cookie", format!("mariner_session={token}"))
            .body(Body::empty())
            .unwrap()
    }

    #[tokio::test]
    async fn admin_can_create_list_and_delete_webhooks() {
        let (state, token, _db) = test_state_with_admin().await;
        let app = test_app(state);

        let res = app
            .clone()
            .oneshot(auth_post(
                &token,
                "/api/v1/webhooks",
                json!({"url": "https://example.com/hook", "event_types": ["library.scanned"]}),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let created = body_json(res).await;
        assert_eq!(created["url"], "https://example.com/hook");
        assert_eq!(created["event_types"][0], "library.scanned");
        assert_eq!(created["enabled"], true);
        let id = created["id"].as_str().unwrap().to_owned();

        let res = app
            .clone()
            .oneshot(auth_get(&token, "/api/v1/webhooks"))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let listed = body_json(res).await;
        assert_eq!(listed["items"].as_array().unwrap().len(), 1);

        let res = app
            .clone()
            .oneshot(auth_delete(&token, &format!("/api/v1/webhooks/{id}")))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);

        let res = app
            .oneshot(auth_get(&token, "/api/v1/webhooks"))
            .await
            .unwrap();
        let listed = body_json(res).await;
        assert_eq!(listed["items"].as_array().unwrap().len(), 0);
    }

    #[tokio::test]
    async fn standard_user_cannot_manage_webhooks() {
        let db = mariner_core::test_support::test_db().await;
        let std_user = mariner_core::test_support::seed_user(&db.handle, "bob", false).await;
        let bob_session = mariner_core::test_support::seed_session(&db.handle, &std_user.id).await;
        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);

        let app = test_app(state);
        let res = app
            .oneshot(auth_post(
                &bob_session.token,
                "/api/v1/webhooks",
                json!({"url": "https://example.com/hook", "event_types": ["library.scanned"]}),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn unauthenticated_webhook_requests_are_rejected() {
        let (state, _token, _db) = test_state_with_admin().await;
        let app = test_app(state);

        for req in [
            Request::builder()
                .method("GET")
                .uri("/api/v1/webhooks")
                .body(Body::empty())
                .unwrap(),
            Request::builder()
                .method("POST")
                .uri("/api/v1/webhooks")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"url": "https://example.com/hook", "event_types": ["library.scanned"]})
                        .to_string(),
                ))
                .unwrap(),
        ] {
            let res = app.clone().oneshot(req).await.unwrap();
            assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
        }
    }

    #[tokio::test]
    async fn create_rejects_invalid_url() {
        let (state, token, _db) = test_state_with_admin().await;
        let app = test_app(state);

        let res = app
            .oneshot(auth_post(
                &token,
                "/api/v1/webhooks",
                json!({"url": "not-a-url", "event_types": ["library.scanned"]}),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    }

    #[tokio::test]
    async fn create_rejects_empty_event_types() {
        let (state, token, _db) = test_state_with_admin().await;
        let app = test_app(state);

        let res = app
            .oneshot(auth_post(
                &token,
                "/api/v1/webhooks",
                json!({"url": "https://example.com/hook", "event_types": []}),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    }

    #[tokio::test]
    async fn delete_missing_webhook_returns_404() {
        let (state, token, _db) = test_state_with_admin().await;
        let app = test_app(state);

        let res = app
            .oneshot(auth_delete(
                &token,
                "/api/v1/webhooks/00000000-0000-4000-8000-000000000000",
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
    }
}
