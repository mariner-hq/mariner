//! Webhook configuration endpoints (MAR-048).
//!
//! Admin-only CRUD for webhook destinations. Each config pairs a URL with the
//! list of event names it wants delivered. Event names are not validated
//! against the current catalog — the catalog grows (party mode, presence),
//! and a config subscribed to a future event should keep working rather than
//! being rejected at creation time.

use crate::error::ApiError;
use crate::error::ErrorBody;
use crate::middleware::auth::AuthUser;
use crate::routes::dto::{WebhookConfigResponse, WebhookConfigsResponse};
use axum::extract::{Path, State};
use axum::{Json, Router};
use mariner_core::domain::WebhookConfigId;
use mariner_core::models::ModelError;
use mariner_core::services::WebhookService;
use serde::Deserialize;
use utoipa::ToSchema;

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
}

/// Require that `auth` is an admin, returning 403 if not.
fn require_admin(auth: &AuthUser) -> Result<(), ApiError> {
    if !auth.is_admin() {
        return Err(ApiError::Model(ModelError::InsufficientPermissions));
    }
    Ok(())
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct CreateWebhookRequest {
    /// Destination URL (http/https only).
    url: String,
    /// Event names to subscribe to (e.g. `library.scanned`, `stream.started`).
    event_types: Vec<String>,
}

/// Create a webhook config (admin only, MAR-034 role gate).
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
    Ok(Json(WebhookConfigsResponse {
        items: configs
            .iter()
            .map(WebhookConfigResponse::from_config)
            .collect(),
    }))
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
    Ok(Json(serde_json::json!({"deleted": true})))
}

// ── Tests ──────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use http_body_util::BodyExt;
    use serde_json::json;
    use tower::util::ServiceExt;

    async fn test_state_with_admin() -> (crate::AppState, String) {
        let pool = mariner_core::test_support::test_pool().await;
        let state = crate::AppState::new(pool, None);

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

        (state, token)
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

    async fn body_json(res: axum::response::Response) -> serde_json::Value {
        let body = res.into_body().collect().await.unwrap().to_bytes();
        serde_json::from_slice(&body).unwrap()
    }

    #[tokio::test]
    async fn admin_can_create_list_and_delete_webhooks() {
        let (state, token) = test_state_with_admin().await;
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

        // List shows the config.
        let res = app
            .clone()
            .oneshot(auth_get(&token, "/api/v1/webhooks"))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let listed = body_json(res).await;
        assert_eq!(listed["items"].as_array().unwrap().len(), 1);

        // Delete removes it.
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
        let (state, _admin_token) = test_state_with_admin().await;

        let std_user = state
            .user_service
            .create_user("bob", "bobpass1", None, false)
            .await
            .expect("create bob");
        let bob_token = state
            .auth_service
            .create_session(std_user.id)
            .await
            .expect("create bob session");

        let app = test_app(state);
        let res = app
            .oneshot(auth_post(
                &bob_token,
                "/api/v1/webhooks",
                json!({"url": "https://example.com/hook", "event_types": ["library.scanned"]}),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn unauthenticated_webhook_requests_are_rejected() {
        let (state, _token) = test_state_with_admin().await;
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
        let (state, token) = test_state_with_admin().await;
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
        let (state, token) = test_state_with_admin().await;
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
        let (state, token) = test_state_with_admin().await;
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
