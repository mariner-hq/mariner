//! Device sign-in: the viewer decides, only the initiating TV receives a bearer.

use crate::AppState;
use crate::error::{ApiError, ErrorBody};
use crate::middleware::{AuthUser, ClientIpExtractor};
use crate::routes::dto::{AuthResponse, DeviceStartResponse};
use axum::extract::{State, rejection::JsonRejection};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::{Json, Router, routing::post};
use mariner_core::services::identity::pairing::{DeviceCode, PairingError, UserCode};
use serde::Deserialize;
use utoipa::ToSchema;

#[cfg(test)]
mod tests;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/auth/device/start", post(start))
        .route("/api/v1/auth/device/approve", post(approve))
        .route("/api/v1/auth/device/poll", post(poll))
        .layer(axum::middleware::map_response(
            |mut response: Response| async move {
                response.headers_mut().insert(
                    header::CACHE_CONTROL,
                    header::HeaderValue::from_static("no-store"),
                );
                response
            },
        ))
}

#[derive(Deserialize, ToSchema)]
pub(crate) struct DeviceDecision {
    user_code: String,
    /// Account shown at confirmation. Must match the authenticated session.
    expected_user_id: String,
    /// Explicit choice: true to approve, false to permanently reject.
    approve: bool,
}

#[derive(Deserialize, ToSchema)]
pub(crate) struct DevicePoll {
    device_code: String,
}

impl From<PairingError> for ApiError {
    fn from(error: PairingError) -> Self {
        match error {
            PairingError::Invalid => Self::BadRequest(error.to_string()),
            PairingError::Limited => Self::TooManyRequests(error.to_string()),
            PairingError::Service(inner) => inner.into(),
        }
    }
}

fn limit(state: &AppState, key: &str) -> Result<(), ApiError> {
    state
        .pairing_limits
        .check(key)
        .map_err(|_| PairingError::Limited)?;
    Ok(())
}

/// Start without a request body or credentials. Display the code separately from the address.
#[utoipa::path(post, path = "/api/v1/auth/device/start", tag = "auth", security(()),
    responses((status = 200, body = DeviceStartResponse), (status = 429, body = ErrorBody)))]
async fn start(
    State(state): State<AppState>,
    ip: ClientIpExtractor,
) -> Result<Json<DeviceStartResponse>, ApiError> {
    limit(&state, &format!("start:{:?}", ip.0))?;
    Ok(Json(state.pairing.start()?.into()))
}

/// Confirm or reject the displayed code once. The approving session must remain valid until redemption.
#[utoipa::path(post, path = "/api/v1/auth/device/approve", tag = "auth", request_body = DeviceDecision,
    responses((status = 204, description = "Decision recorded"), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 409, description = "Account changed", body = ErrorBody),
        (status = 429, body = ErrorBody)))]
async fn approve(
    State(state): State<AppState>,
    auth: AuthUser,
    ip: ClientIpExtractor,
    body: Result<Json<DeviceDecision>, JsonRejection>,
) -> Result<StatusCode, ApiError> {
    limit(&state, &format!("approve:{:?}", ip.0))?;
    limit(&state, &format!("account:{}", auth.id()))?;
    let Json(decision) = body.map_err(|_| PairingError::Invalid)?;
    if decision.expected_user_id != auth.id().to_string() {
        return Err(ApiError::Conflict("Account changed. Confirm again.".into()));
    }
    state.pairing.decide(
        &UserCode::parse(decision.user_code)?,
        auth.id(),
        auth.session_id,
        decision.approve,
    )?;
    Ok(StatusCode::NO_CONTENT)
}

/// Poll with only the private code. On success use the returned bearer; no cookies are set.
#[utoipa::path(post, path = "/api/v1/auth/device/poll", tag = "auth", security(()), request_body = DevicePoll,
    responses((status = 200, body = AuthResponse), (status = 202, description = "Awaiting viewer decision"),
        (status = 400, description = "Invalid, expired, rejected, revoked or consumed", body = ErrorBody),
        (status = 429, description = "Slow down before polling again", body = ErrorBody),
        (status = 500, body = ErrorBody), (status = 503, body = ErrorBody)))]
async fn poll(
    State(state): State<AppState>,
    body: Result<Json<DevicePoll>, JsonRejection>,
) -> Result<Response, ApiError> {
    let Json(request) = body.map_err(|_| PairingError::Invalid)?;
    let Some((token, viewer)) = state
        .pairing
        .poll(
            &DeviceCode::parse(&request.device_code)?,
            &state.auth_service,
        )
        .await?
    else {
        return Ok(StatusCode::ACCEPTED.into_response());
    };
    Ok(Json(AuthResponse::new(&viewer.user, &viewer.profile, &token)).into_response())
}
