//! Device management endpoints (MAR-096).
//!
//! Self-service: the caller's own devices under `/api/v1/me/devices/*`.
//! Admin: every device under `/api/v1/devices/*`. Device tokens link sessions
//! to a device but are never auth credentials, so these routes only expose the
//! device list and its revoke/rename/merge actions.

use crate::error::ApiError;
use crate::error::ErrorBody;
use crate::middleware::{require_admin, AuthUser};
use crate::routes::dto;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, patch, post};
use axum::{Json, Router};
use mariner_core::DeviceId;
use serde::Deserialize;
use utoipa::ToSchema;

/// Routes for `/api/v1/me/devices/*` and `/api/v1/devices/*`.
pub fn router() -> Router<crate::AppState> {
    Router::new()
        .route("/api/v1/me/devices", get(list_own_devices))
        .route("/api/v1/me/devices/:id", patch(rename_own_device))
        .route("/api/v1/me/devices/:id/revoke", post(revoke_own_device))
        .route("/api/v1/me/devices/:id/merge", post(merge_own_device))
        .route("/api/v1/devices", get(list_all_devices))
        .route("/api/v1/devices/:id/revoke", post(revoke_device))
}

#[derive(Debug, Deserialize, ToSchema)]
pub(crate) struct RenameDeviceRequest {
    /// New user-facing name; `null` clears it.
    name: Option<String>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub(crate) struct MergeDeviceRequest {
    /// The device to merge this one into (both must belong to the caller).
    target_id: String,
}

/// The caller's own devices, newest-seen first.
#[utoipa::path(
    get,
    path = "/api/v1/me/devices",
    responses(
        (status = 200, description = "The caller's devices", body = Vec<dto::DeviceResponse>),
        (status = 401, description = "Authentication required"),
    ),
    tag = "me"
)]
async fn list_own_devices(
    State(state): State<crate::AppState>,
    auth: AuthUser,
) -> Result<Json<Vec<dto::DeviceResponse>>, ApiError> {
    let devices = state.device_service.list_for_user(&auth.id()).await?;
    Ok(Json(
        devices
            .iter()
            .map(dto::DeviceResponse::from_counts)
            .collect(),
    ))
}

/// Rename one of the caller's devices.
#[utoipa::path(
    patch,
    path = "/api/v1/me/devices/{id}",
    request_body = RenameDeviceRequest,
    responses(
        (status = 204, description = "Device renamed"),
        (status = 401, description = "Authentication required"),
        (status = 404, description = "Device not found", body = ErrorBody),
    ),
    tag = "me"
)]
async fn rename_own_device(
    State(state): State<crate::AppState>,
    auth: AuthUser,
    Path(id): Path<String>,
    Json(req): Json<RenameDeviceRequest>,
) -> Result<StatusCode, ApiError> {
    let id = DeviceId::parse_str(&id)?;
    state
        .device_service
        .rename(&id, &auth.id(), false, req.name.as_deref())
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Revoke every session on one of the caller's devices.
#[utoipa::path(
    post,
    path = "/api/v1/me/devices/{id}/revoke",
    responses(
        (status = 204, description = "Device sessions revoked"),
        (status = 401, description = "Authentication required"),
        (status = 404, description = "Device not found", body = ErrorBody),
    ),
    tag = "me"
)]
async fn revoke_own_device(
    State(state): State<crate::AppState>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    let id = DeviceId::parse_str(&id)?;
    state.device_service.revoke(&id, &auth.id(), false).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Merge one of the caller's devices into another (same account).
#[utoipa::path(
    post,
    path = "/api/v1/me/devices/{id}/merge",
    request_body = MergeDeviceRequest,
    responses(
        (status = 204, description = "Device merged"),
        (status = 401, description = "Authentication required"),
        (status = 404, description = "Device not found", body = ErrorBody),
    ),
    tag = "me"
)]
async fn merge_own_device(
    State(state): State<crate::AppState>,
    auth: AuthUser,
    Path(id): Path<String>,
    Json(req): Json<MergeDeviceRequest>,
) -> Result<StatusCode, ApiError> {
    let source = DeviceId::parse_str(&id)?;
    let target = DeviceId::parse_str(&req.target_id)?;
    state
        .device_service
        .merge(&source, &target, &auth.id(), false)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Every device with its owner. Admin only.
#[utoipa::path(
    get,
    path = "/api/v1/devices",
    responses(
        (status = 200, description = "All devices", body = Vec<dto::DeviceResponse>),
        (status = 401, description = "Authentication required"),
        (status = 403, description = "Admin only"),
    ),
    tag = "devices"
)]
async fn list_all_devices(
    State(state): State<crate::AppState>,
    auth: AuthUser,
) -> Result<Json<Vec<dto::DeviceResponse>>, ApiError> {
    require_admin(&auth)?;
    let devices = state.device_service.list_all().await?;
    Ok(Json(
        devices
            .iter()
            .map(dto::DeviceResponse::from_admin)
            .collect(),
    ))
}

/// Revoke every session on a device. Admin only.
#[utoipa::path(
    post,
    path = "/api/v1/devices/{id}/revoke",
    responses(
        (status = 204, description = "Device sessions revoked"),
        (status = 401, description = "Authentication required"),
        (status = 403, description = "Admin only"),
        (status = 404, description = "Device not found", body = ErrorBody),
    ),
    tag = "devices"
)]
async fn revoke_device(
    State(state): State<crate::AppState>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    require_admin(&auth)?;
    let id = DeviceId::parse_str(&id)?;
    state.device_service.revoke(&id, &auth.id(), true).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_helpers::{authenticated_test_state, body_json};
    use axum::body::Body;
    use axum::http::header;
    use axum::http::Request;
    use tower::util::ServiceExt;

    fn test_app(state: crate::AppState) -> axum::Router {
        crate::routes::auth::router()
            .merge(router())
            .with_state(state)
    }

    /// Pull one cookie's value out of a response's `Set-Cookie` headers.
    fn response_cookie(res: &axum::response::Response, name: &str) -> Option<String> {
        for value in res.headers().get_all(header::SET_COOKIE) {
            let text = value.to_str().ok()?;
            for pair in text.split(';') {
                if let Some((k, v)) = pair.trim().split_once('=') {
                    if k == name {
                        return Some(v.to_owned());
                    }
                }
            }
        }
        None
    }

    #[tokio::test]
    async fn second_login_reuses_the_device_and_revoke_signs_it_out() {
        let (state, _seeded_token, _db) = authenticated_test_state().await;
        let app = test_app(state);

        let body = serde_json::json!({"username": "admin", "password": "password"}).to_string();
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/auth/login")
                    .header("content-type", "application/json")
                    .header(
                        "user-agent",
                        "Mozilla/5.0 (Macintosh) AppleWebKit/537.36 Chrome/120.0 Safari/537.36",
                    )
                    .body(Body::from(body.clone()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let first_device = response_cookie(&res, "mariner_device").expect("device cookie");

        // Second login presents the device cookie → same device.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/auth/login")
                    .header("content-type", "application/json")
                    .header("cookie", format!("mariner_device={first_device}"))
                    .body(Body::from(body))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK, "second login must succeed");
        let session = response_cookie(&res, "mariner_session").expect("session cookie");
        assert_eq!(
            response_cookie(&res, "mariner_device").as_deref(),
            Some(first_device.as_str()),
            "the same device token is reused across logins"
        );

        // One device, two sessions.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/me/devices")
                    .header("cookie", format!("mariner_session={session}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        let devices = body.as_array().unwrap();
        assert_eq!(devices.len(), 1, "both logins share one device");
        assert_eq!(devices[0]["session_count"], 2);
        assert_eq!(devices[0]["label"], "Chrome on macOS");
        let device_id = devices[0]["id"].as_str().unwrap().to_owned();

        // Revoking the device signs out every session on it.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1/me/devices/{device_id}/revoke"))
                    .header("cookie", format!("mariner_session={session}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NO_CONTENT);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/auth/me")
                    .header("cookie", format!("mariner_session={session}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }
}
