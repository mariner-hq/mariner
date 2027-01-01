//! Authentication endpoints — login, logout, first-run registration, and OIDC.
//!
//! Session tokens are set as `HttpOnly` cookies (`mariner_session`) and also
//! returned in the body for API clients that send them as
//! `Authorization: Bearer <token>`. OIDC login redirects to the provider and
//! back through `/api/v1/auth/oidc/callback`.

use crate::error::ApiError;
// Used in #[utoipa::path] — not referenced in non-macro Rust code.
#[allow(unused_imports)]
use crate::error::ErrorBody;
use crate::middleware::AuthUser;
use crate::routes::dto;
use axum::extract::State;
use axum::http::header;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use mariner_core::ModelError;
use serde::Deserialize;
use utoipa::ToSchema;

/// Session cookie name — client must send this on authenticated requests.
pub const SESSION_COOKIE: &str = "mariner_session";

/// Device cookie name — a long-lived, opaque, non-credential token that groups
/// logins from one browser installation into a single device.
pub const DEVICE_COOKIE: &str = "mariner_device";

/// ~400 days, the browser's accepted cookie lifetime cap.
const DEVICE_COOKIE_MAX_AGE_SECONDS: i64 = 400 * 24 * 3600;

/// Routes for `/api/v1/auth/*`.
pub fn router() -> Router<crate::AppState> {
    Router::new()
        .merge(super::pairing::router())
        .route("/api/v1/auth/login", post(login))
        .route("/api/v1/auth/logout", post(logout))
        .route("/api/v1/auth/register", post(register))
        .route("/api/v1/auth/registration-status", get(registration_status))
        .route("/api/v1/admin/setup", get(setup_status).put(complete_setup))
        .route("/api/v1/auth/me", get(me))
        .route("/api/v1/auth/pin-override", post(pin_override))
        .route("/api/v1/auth/oidc/login", get(oidc_login))
        .route("/api/v1/auth/oidc/callback", get(oidc_callback))
}

/// No `Debug`: carries a plaintext credential.
#[derive(Deserialize, ToSchema)]
pub(crate) struct LoginRequest {
    username: String,
    password: String,
}

/// No `Debug`: carries a plaintext credential.
#[derive(Deserialize, ToSchema)]
pub(crate) struct RegisterRequest {
    username: String,
    password: String,
    #[serde(default)]
    display_name: Option<String>,
}

/// No `Debug`: carries a plaintext credential.
#[derive(Deserialize, ToSchema)]
pub(crate) struct PinOverrideRequest {
    /// The short numeric PIN set by the admin on this account.
    pin: String,
}

#[derive(serde::Serialize, ToSchema)]
pub(crate) struct AuthResponse {
    user: dto::UserResponse,
    /// Opaque session token. Send it as `Authorization: Bearer <token>` on API
    /// requests or rely on the `mariner_session` cookie set by the same response.
    token: String,
}

impl AuthResponse {
    pub(super) fn new(
        user: &mariner_core::User,
        profile: &mariner_core::Profile,
        token: &str,
    ) -> Self {
        Self {
            user: dto::UserResponse::from_user_and_profile(user, profile),
            token: token.to_owned(),
        }
    }
}

/// Authenticate with username + password. On success, creates a session and
/// returns the token both in the response body and as an HttpOnly cookie.
#[utoipa::path(
    post,
    path = "/api/v1/auth/login",
    responses(
        (status = 200, description = "Login successful", body = AuthResponse),
        (status = 401, description = "Invalid credentials"),
        (status = 429, description = "Too many attempts — retry later"),
        (status = 500, description = "Internal server error"),
    ),
    tag = "auth",
    security(())
)]
async fn login(
    State(state): State<crate::AppState>,
    client_ip: crate::middleware::ClientIpExtractor,
    headers: axum::http::HeaderMap,
    Json(req): Json<LoginRequest>,
) -> Result<axum::response::Response, ApiError> {
    check_auth_rate_limit(&state, &client_ip, &req.username)?;

    let user = state
        .user_service
        .verify_credentials(&req.username, &req.password)
        .await?;

    let (token, cookies) = start_device_session(&state, user.id.clone(), &headers).await?;

    tracing::info!(user_id = %user.id, username = %user.username, "user logged in");

    let profile = state.profile_service.find_for_user(user.id.clone()).await?;
    let body = AuthResponse::new(&user, &profile, &token);

    // Append both cookies; a fixed-size header array would drop the duplicate
    // `Set-Cookie` name.
    let mut response = (axum::http::StatusCode::OK, Json(body)).into_response();
    for (name, value) in cookies {
        response.headers_mut().append(name, value);
    }
    Ok(response)
}

/// Resolve the caller's device, create a device-linked session, and return the
/// session token plus the two response cookies (session + device). The device
/// cookie groups future logins from the same browser into one device.
async fn start_device_session(
    state: &crate::AppState,
    user_id: mariner_core::UserId,
    headers: &axum::http::HeaderMap,
) -> Result<(String, [(header::HeaderName, header::HeaderValue); 2]), ApiError> {
    let presented = extract_device_token(headers);
    let user_agent = headers
        .get(header::USER_AGENT)
        .and_then(|value| value.to_str().ok());
    let resolved = state
        .device_service
        .resolve(user_id.clone(), presented.as_deref(), user_agent)
        .await?;
    let token = state
        .auth_service
        .create_session_for_device(user_id, resolved.device.id.clone())
        .await?;
    let session_cookie = set_cookie_header(&token, state.auth_service.session_expiry_seconds())?;
    let device_cookie = device_cookie_header(&resolved.token)?;
    Ok((token, [session_cookie, device_cookie]))
}

/// The device token a client presented — the native header first (future
/// apps), then the long-lived cookie.
fn extract_device_token(headers: &axum::http::HeaderMap) -> Option<String> {
    if let Some(value) = headers
        .get("x-mariner-device")
        .and_then(|value| value.to_str().ok())
    {
        let value = value.trim();
        if !value.is_empty() {
            return Some(value.to_owned());
        }
    }
    extract_cookie_value(headers, DEVICE_COOKIE)
}

fn device_cookie_header(
    token: &str,
) -> Result<(header::HeaderName, header::HeaderValue), ApiError> {
    let cookie = format!(
        "{DEVICE_COOKIE}={token}; HttpOnly; Secure; SameSite=Lax; Path=/; \
         Max-Age={DEVICE_COOKIE_MAX_AGE_SECONDS}",
    );
    header::HeaderValue::from_str(&cookie)
        .map(|value| (header::SET_COOKIE, value))
        .map_err(|e| ApiError::Internal(format!("failed to build device cookie: {e}")))
}

/// Record an auth attempt against the per-(IP, account) limiter, returning 429
/// with the retry window when exhausted. Runs before credential verification
/// so a scripted attack cannot burn Argon2id cycles past the budget.
fn check_auth_rate_limit(
    state: &crate::AppState,
    client_ip: &crate::middleware::ClientIpExtractor,
    account: &str,
) -> Result<(), ApiError> {
    let ip = client_ip
        .0
        .map(|ip| ip.to_string())
        .unwrap_or_else(|| "unknown".to_owned());
    match state.auth_rate_limiter.check(&format!("{ip}:{account}")) {
        Ok(()) => Ok(()),
        Err(retry_after) => Err(ApiError::TooManyRequests(format!(
            "too many attempts — retry in {retry_after}s"
        ))),
    }
}

/// Set-Cookie header builder — used by login and register to set the session
/// cookie on the response.
fn set_cookie_header(
    token: &str,
    max_age_seconds: i64,
) -> Result<(header::HeaderName, header::HeaderValue), ApiError> {
    let cookie = format!(
        "{SESSION_COOKIE}={token}; HttpOnly; Secure; SameSite=Lax; Path=/; Max-Age={max_age_seconds}",
    );
    // Infallible in practice; mapped to a 500 rather than a panic.
    header::HeaderValue::from_str(&cookie)
        .map(|value| (header::SET_COOKIE, value))
        .map_err(|e| ApiError::Internal(format!("failed to build session cookie: {e}")))
}

/// Destroy the current session (logout). Requires an active session
/// — unauthenticated requests receive 401.
#[utoipa::path(
    post,
    path = "/api/v1/auth/logout",
    responses(
        (status = 200, description = "Logged out"),
        (status = 401, description = "Authentication required"),
        (status = 500, description = "Internal server error"),
    ),
    tag = "auth"
)]
async fn logout(
    State(state): State<crate::AppState>,
    auth: AuthUser,
) -> Result<Json<serde_json::Value>, ApiError> {
    state
        .auth_service
        .destroy_session(&auth.session_token)
        .await?;

    tracing::info!(
        user_id = %auth.id(),
        "user logged out"
    );

    Ok(Json(serde_json::json!({"status": "logged_out"})))
}

/// Discover first-run eligibility without consuming a registration attempt.
#[utoipa::path(get, path = "/api/v1/auth/registration-status", tag = "auth", security(()),
    responses((status = 200, body = dto::RegistrationStatus), (status = 500, body = ErrorBody)))]
async fn registration_status(
    State(state): State<crate::AppState>,
) -> Result<impl IntoResponse, ApiError> {
    let open = state.user_service.registration_open().await?;
    Ok((
        [(header::CACHE_CONTROL, "no-store")],
        Json(dto::RegistrationStatus::new(open)),
    ))
}

/// Read installation setup completion. Admin only.
#[utoipa::path(get, path = "/api/v1/admin/setup", tag = "admin",
    responses((status = 200, body = dto::SetupStatus), (status = 401, body = ErrorBody), (status = 403, body = ErrorBody), (status = 500, body = ErrorBody)))]
async fn setup_status(
    auth: AuthUser,
    State(state): State<crate::AppState>,
) -> Result<Json<dto::SetupStatus>, ApiError> {
    crate::middleware::require_admin(&auth)?;
    Ok(Json(dto::SetupStatus::new(
        state.installation_service.setup_status().await?,
    )))
}

/// Permanently complete installation setup. Repeated requests preserve the original timestamp.
#[utoipa::path(put, path = "/api/v1/admin/setup", tag = "admin",
    responses((status = 204, description = "Setup complete"), (status = 401, body = ErrorBody), (status = 403, body = ErrorBody), (status = 500, body = ErrorBody), (status = 503, description = "Writer unavailable", body = ErrorBody)))]
async fn complete_setup(
    auth: AuthUser,
    State(state): State<crate::AppState>,
) -> Result<axum::http::StatusCode, ApiError> {
    crate::middleware::require_admin(&auth)?;
    state.installation_service.complete_setup().await?;
    Ok(axum::http::StatusCode::NO_CONTENT)
}

/// First-run registration — creates the initial admin account. Only succeeds
/// when no users exist yet. After the first admin is created, this
/// endpoint returns 403.
#[utoipa::path(
    post,
    path = "/api/v1/auth/register",
    responses(
        (status = 201, description = "First admin created", body = AuthResponse),
        (status = 403, description = "Registration is closed", body = ErrorBody),
        (status = 422, description = "Validation failed (e.g. password shorter than 8 characters)", body = ErrorBody),
        (status = 429, description = "Too many attempts — retry later"),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "auth",
    security(())
)]
async fn register(
    State(state): State<crate::AppState>,
    client_ip: crate::middleware::ClientIpExtractor,
    headers: axum::http::HeaderMap,
    Json(req): Json<RegisterRequest>,
) -> Result<axum::response::Response, ApiError> {
    check_auth_rate_limit(&state, &client_ip, &req.username)?;

    let user = state
        .user_service
        .register_first_admin(&req.username, &req.password, req.display_name.as_deref())
        .await?;

    let (token, cookies) = start_device_session(&state, user.id.clone(), &headers).await?;

    tracing::info!(user_id = %user.id, username = %user.username, "first admin registered");

    let profile = state.profile_service.find_for_user(user.id.clone()).await?;
    let body = AuthResponse::new(&user, &profile, &token);

    let mut response = (axum::http::StatusCode::CREATED, Json(body)).into_response();
    for (name, value) in cookies {
        response.headers_mut().append(name, value);
    }
    Ok(response)
}

/// Return the currently authenticated user. Requires a valid session.
#[utoipa::path(
    get,
    path = "/api/v1/auth/me",
    responses(
        (status = 200, description = "Current user", body = dto::UserResponse),
        (status = 401, description = "Authentication required"),
        (status = 500, description = "Internal server error"),
    ),
    tag = "auth"
)]
async fn me(auth: AuthUser) -> Result<Json<dto::UserResponse>, ApiError> {
    Ok(Json(dto::UserResponse::from_user_and_profile(
        &auth.user,
        &auth.profile,
    )))
}

/// Verify the session PIN and lift the account's content restriction for
/// the remainder of this session.
///
/// The PIN is a short numeric credential, separate from the account
/// password, that a parent can enter on a restricted kid's session to let
/// them watch one specific thing. It never changes the stored max rating —
/// the override is session-scoped and dies with the session.
#[utoipa::path(
    post,
    path = "/api/v1/auth/pin-override",
    responses(
        (status = 200, description = "Restriction lifted for this session", body = serde_json::Value),
        (status = 401, description = "Authentication required, or incorrect PIN"),
        (status = 422, description = "No restriction/PIN configured for this account"),
        (status = 429, description = "Too many wrong PIN attempts"),
        (status = 500, description = "Internal server error"),
    ),
    tag = "auth"
)]
async fn pin_override(
    State(state): State<crate::AppState>,
    auth: AuthUser,
    client_ip: crate::middleware::ClientIpExtractor,
    Json(req): Json<PinOverrideRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    // Rate-limit wrong-PIN guesses on top of the per-account lockout.
    check_auth_rate_limit(&state, &client_ip, &auth.user.username)?;

    // Nothing to lift without an active restriction; same logic as every handler.
    if mariner_core::parental::ContentRestriction::for_session(
        auth.is_admin(),
        auth.profile.max_content_rating.as_deref(),
        auth.pin_override_active,
    )
    .is_none()
    {
        return Err(ApiError::Model(ModelError::InvalidFieldValue {
            field_name: "pin".into(),
            message: "this account has no content restriction to lift".into(),
        }));
    }

    // The middleware's AuthUser snapshot excludes PIN state (a hot-path
    // optimisation), so re-read; one extra query on this rare endpoint is fine.
    let fresh = state.user_service.find_by_id(auth.id()).await?;
    if fresh.pin_hash.is_none() {
        return Err(ApiError::Model(ModelError::InvalidFieldValue {
            field_name: "pin".into(),
            message: "no PIN configured for this account".into(),
        }));
    }

    let check = state.user_service.verify_pin(&fresh, &req.pin).await?;
    match check {
        mariner_core::services::PinCheck::Locked {
            retry_after_seconds,
        } => {
            return Err(ApiError::Model(ModelError::PinLocked {
                retry_after_seconds,
            }));
        }
        mariner_core::services::PinCheck::Invalid => {
            return Err(ApiError::Model(ModelError::InvalidPin));
        }
        mariner_core::services::PinCheck::Valid => {}
    }

    let expires_at = state
        .auth_service
        .activate_pin_override(&auth.session_token)
        .await?;

    tracing::info!(
        user_id = %auth.id(),
        expires_at,
        "content restriction lifted via PIN for this session"
    );

    Ok(Json(serde_json::json!({
        "status": "override_active",
        "expires_at": expires_at,
    })))
}

/// OIDC cookie names for storing the CSRF token and nonce between the
/// login redirect and the callback.
const OIDC_CSRF_COOKIE: &str = "mariner_oidc_csrf";
const OIDC_NONCE_COOKIE: &str = "mariner_oidc_nonce";

/// Redirect the user to the OIDC provider's authorization endpoint.
/// Stores the CSRF token and nonce in short-lived cookies so the callback
/// can verify them. Returns 503 if OIDC is not configured.
#[utoipa::path(
    get,
    path = "/api/v1/auth/oidc/login",
    responses(
        (status = 302, description = "Redirect to identity provider"),
        (status = 503, description = "OIDC not configured"),
        (status = 500, description = "Internal server error"),
    ),
    tag = "auth",
    security(())
)]
async fn oidc_login(
    State(state): State<crate::AppState>,
) -> Result<axum::response::Response, ApiError> {
    let oidc = state
        .oidc_service
        .as_ref()
        .ok_or_else(|| ApiError::ServiceUnavailable("OIDC is not configured".into()))?;

    let (auth_url, csrf_token, nonce) = oidc.build_auth_url();

    // Store CSRF token and nonce in short-lived cookies (5 minutes).
    let csrf_cookie = make_oidc_cookie(OIDC_CSRF_COOKIE, csrf_token.secret());
    let nonce_cookie = make_oidc_cookie(OIDC_NONCE_COOKIE, nonce.secret());

    axum::response::Response::builder()
        .status(axum::http::StatusCode::FOUND)
        .header(axum::http::header::LOCATION, &auth_url)
        .header(axum::http::header::SET_COOKIE, csrf_cookie)
        .header(axum::http::header::SET_COOKIE, nonce_cookie)
        .body(axum::body::Body::empty())
        .map_err(|e| ApiError::Internal(format!("failed to build OIDC redirect response: {e}")))
}

/// Handle the OIDC callback — exchange the authorization code, verify the
/// ID token, find or create the local user, and create a Mariner session.
#[utoipa::path(
    get,
    path = "/api/v1/auth/oidc/callback",
    params(
        ("code" = String, Query, description = "Authorization code from provider"),
        ("state" = String, Query, description = "CSRF state token")
    ),
    responses(
        (status = 302, description = "Redirect to app root with session cookie set"),
        (status = 401, description = "Invalid credentials (code/state mismatch)"),
        (status = 503, description = "OIDC not configured"),
        (status = 500, description = "Internal server error"),
    ),
    tag = "auth",
    security(())
)]
async fn oidc_callback(
    State(state): State<crate::AppState>,
    axum::extract::Query(params): axum::extract::Query<std::collections::HashMap<String, String>>,
    headers: axum::http::HeaderMap,
) -> Result<axum::response::Response, ApiError> {
    let oidc = state
        .oidc_service
        .clone()
        .ok_or_else(|| ApiError::ServiceUnavailable("OIDC is not configured".into()))?;

    let code = params
        .get("code")
        .ok_or_else(|| ApiError::BadRequest("missing authorization code".into()))?
        .clone();

    // CSRF: compare the OIDC `state` param against the CSRF cookie set by oidc_login.
    let state_param = params.get("state").cloned().unwrap_or_default();
    let csrf_cookie = extract_cookie_value(&headers, OIDC_CSRF_COOKIE).unwrap_or_default();
    use subtle::ConstantTimeEq;
    let state_matches = state_param
        .as_bytes()
        .ct_eq(csrf_cookie.as_bytes())
        .unwrap_u8()
        == 1;
    if state_param.is_empty() || !state_matches {
        return Err(ApiError::BadRequest("CSRF token mismatch".into()));
    }

    let nonce_value = extract_cookie_value(&headers, OIDC_NONCE_COOKIE).unwrap_or_default();
    let nonce = openidconnect::Nonce::new(nonce_value);

    // Clone auth_service before the await — avoids Send-bound issues.
    let auth = state.auth_service.clone();

    let result = oidc.verify_callback(code, nonce).await.map_err(|e| {
        tracing::warn!(error = %e, "OIDC callback verification failed");
        ApiError::Model(mariner_core::ModelError::InvalidCredentials)
    })?;

    let presented = extract_device_token(&headers);
    let user_agent = headers
        .get(header::USER_AGENT)
        .and_then(|value| value.to_str().ok());
    let resolved = state
        .device_service
        .resolve(result.user.id.clone(), presented.as_deref(), user_agent)
        .await?;
    let token = auth
        .create_session_for_device(result.user.id.clone(), resolved.device.id.clone())
        .await?;

    tracing::info!(
        user_id = %result.user.id,
        username = %result.user.username,
        is_new = result.is_new_user,
        "OIDC login successful"
    );

    let cookie = set_cookie_header(&token, auth.session_expiry_seconds())?;
    let device_cookie = device_cookie_header(&resolved.token)?;

    axum::response::Response::builder()
        .status(axum::http::StatusCode::FOUND)
        .header(axum::http::header::LOCATION, "/")
        .header(axum::http::header::SET_COOKIE, cookie.1)
        .header(axum::http::header::SET_COOKIE, device_cookie.1)
        .header(
            axum::http::header::SET_COOKIE,
            clear_oidc_cookie(OIDC_CSRF_COOKIE),
        )
        .header(
            axum::http::header::SET_COOKIE,
            clear_oidc_cookie(OIDC_NONCE_COOKIE),
        )
        .body(axum::body::Body::empty())
        .map_err(|e| ApiError::Internal(format!("failed to build OIDC callback response: {e}")))
}

/// Build a short-lived HttpOnly cookie for OIDC state.
fn make_oidc_cookie(name: &str, value: &str) -> String {
    format!("{name}={value}; HttpOnly; Secure; SameSite=Lax; Path=/api/v1/auth/oidc; Max-Age=300")
}

/// Clear an OIDC cookie.
fn clear_oidc_cookie(name: &str) -> String {
    format!("{name}=; HttpOnly; Secure; SameSite=Lax; Path=/api/v1/auth/oidc; Max-Age=0")
}

/// Extract a cookie value from the request headers.
fn extract_cookie_value(headers: &axum::http::HeaderMap, name: &str) -> Option<String> {
    let cookie_header = headers.get("cookie")?.to_str().ok()?;
    for pair in cookie_header.split(';') {
        let pair = pair.trim();
        if let Some((key, value)) = pair.split_once('=')
            && key.trim() == name
            && !value.trim().is_empty()
        {
            return Some(value.trim().to_owned());
        }
    }
    None
}
#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use http_body_util::BodyExt;
    use serde_json::json;
    use tower::util::ServiceExt;

    /// Create an AppState with a spawned WriteActor and all handles injected.
    async fn test_state() -> (crate::AppState, mariner_core::test_support::TestDb) {
        let db = mariner_core::test_support::test_db().await;
        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
        (state, db)
    }

    /// Build a test app with all auth routes.
    fn test_app(state: crate::AppState) -> axum::Router {
        router().with_state(state)
    }

    #[tokio::test]
    async fn discovery_is_read_only_and_reflects_registration() {
        let (state, _db) = test_state().await;
        let app = test_app(state.clone());
        for open in [true, false] {
            for _ in 0..12 {
                let res = app
                    .clone()
                    .oneshot(
                        Request::get("/api/v1/auth/registration-status")
                            .body(Body::empty())
                            .unwrap(),
                    )
                    .await
                    .unwrap();
                assert_eq!(res.status(), 200);
                assert_eq!(res.headers()[header::CACHE_CONTROL], "no-store");
                let body = res.into_body().collect().await.unwrap().to_bytes();
                assert_eq!(
                    serde_json::from_slice::<serde_json::Value>(&body).unwrap(),
                    json!({"registration_open": open})
                );
            }
            if open {
                let res = app
                    .clone()
                    .oneshot(
                        Request::post("/api/v1/auth/register")
                            .header("content-type", "application/json")
                            .body(Body::from(
                                json!({"username":"admin","password":"password"}).to_string(),
                            ))
                            .unwrap(),
                    )
                    .await
                    .unwrap();
                assert_eq!(res.status(), 201);
            }
        }
    }

    #[tokio::test]
    async fn standard_users_cannot_read_or_complete_setup() {
        let db = mariner_core::test_support::test_db().await;
        let (state, token) = crate::test_helpers::standard_user_state(&db, &[], None).await;
        let app = test_app(state);
        for method in ["GET", "PUT"] {
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method(method)
                        .uri("/api/v1/admin/setup")
                        .header(header::AUTHORIZATION, format!("Bearer {token}"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), 403);
        }
    }

    #[tokio::test]
    async fn setup_distinguishes_existing_libraries_from_explicit_completion() {
        let (state, token, db) = crate::test_helpers::authenticated_test_state().await;
        mariner_core::test_support::seed_library(
            &db.handle,
            "Movies",
            mariner_core::LibraryType::Movie,
            "/movies",
        )
        .await;
        let response = test_app(state)
            .oneshot(
                Request::get("/api/v1/admin/setup")
                    .header(header::AUTHORIZATION, format!("Bearer {token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        let body = response.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&body).unwrap(),
            json!({"setup_completed":false,"has_libraries":true})
        );
    }

    #[tokio::test]
    async fn setup_requires_auth_and_completion_is_idempotent() {
        let (state, token, _db) = crate::test_helpers::authenticated_test_state().await;
        let app = test_app(state);
        for method in ["GET", "PUT"] {
            let res = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method(method)
                        .uri("/api/v1/admin/setup")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(res.status(), 401);
        }
        for (method, status, completed) in [
            ("GET", 200, false),
            ("PUT", 204, true),
            ("PUT", 204, true),
            ("GET", 200, true),
        ] {
            let res = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method(method)
                        .uri("/api/v1/admin/setup")
                        .header(header::AUTHORIZATION, format!("Bearer {token}"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(res.status(), status);
            if method == "GET" {
                let body = res.into_body().collect().await.unwrap().to_bytes();
                assert_eq!(
                    serde_json::from_slice::<serde_json::Value>(&body).unwrap(),
                    json!({"setup_completed":completed,"has_libraries":false})
                );
            }
        }
    }

    #[tokio::test]
    async fn first_run_register_creates_admin() {
        let (state, _db) = test_state().await;
        let app = test_app(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/auth/register")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({"username": "admin", "password": "hunter22", "display_name": "Admin"}).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), axum::http::StatusCode::CREATED);

        let body = res.into_body().collect().await.unwrap().to_bytes();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(json["user"]["username"], "admin");
        assert_eq!(json["user"]["is_admin"], true);
        assert!(!json["token"].as_str().unwrap().is_empty());
    }

    #[tokio::test]
    async fn second_register_is_rejected() {
        let (state, _token, _db) = crate::test_helpers::authenticated_test_state().await;

        let app = test_app(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/auth/register")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({"username": "admin2", "password": "pass2"}).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), axum::http::StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn login_with_correct_credentials_returns_token() {
        let db = mariner_core::test_support::test_db().await;
        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
        let _ = state
            .user_service
            .register_first_admin("admin", "hunter22", None)
            .await
            .expect("register");

        let app = test_app(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/auth/login")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({"username": "admin", "password": "hunter22"}).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), axum::http::StatusCode::OK);

        let body = res.into_body().collect().await.unwrap().to_bytes();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(json["user"]["username"], "admin");
        assert!(!json["token"].as_str().unwrap().is_empty());
    }

    #[tokio::test]
    async fn login_with_wrong_password_returns_401() {
        let db = mariner_core::test_support::test_db().await;
        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
        let _ = state
            .user_service
            .register_first_admin("admin", "correct1", None)
            .await
            .expect("register");

        let app = test_app(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/auth/login")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({"username": "admin", "password": "wrong!!!"}).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), axum::http::StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn login_with_nonexistent_user_returns_401() {
        let (state, _token, _db) = crate::test_helpers::authenticated_test_state().await;

        let app = test_app(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/auth/login")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({"username": "nobody", "password": "any"}).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();

        // Must be 401 (not 404) — avoid username enumeration.
        assert_eq!(res.status(), axum::http::StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn me_returns_authenticated_user() {
        let db = mariner_core::test_support::test_db().await;
        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
        let user = state
            .user_service
            .register_first_admin("admin", "password", Some("Admin User"))
            .await
            .expect("register");
        let token = state
            .auth_service
            .create_session(user.id)
            .await
            .expect("create session");

        let app = test_app(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/auth/me")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), axum::http::StatusCode::OK);

        let body = res.into_body().collect().await.unwrap().to_bytes();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(json["username"], "admin");
        assert_eq!(json["display_name"], "Admin User");
    }

    #[tokio::test]
    async fn me_without_session_returns_401() {
        let (state, _token, _db) = crate::test_helpers::authenticated_test_state().await;
        let app = test_app(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/auth/me")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), axum::http::StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn me_accepts_bearer_token() {
        let (state, token, _db) = crate::test_helpers::authenticated_test_state().await;
        let app = test_app(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/auth/me")
                    .header("authorization", format!("Bearer {token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), axum::http::StatusCode::OK);
        let body = res.into_body().collect().await.unwrap().to_bytes();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(json["username"], "admin");
    }

    #[tokio::test]
    async fn me_with_expired_bearer_token_returns_401() {
        let (state, token, db) = crate::test_helpers::authenticated_test_state().await;
        let session = mariner_core::models::session::find_by_token(&db.pool, &token)
            .await
            .expect("look up session")
            .expect("session exists");
        let now = mariner_core::util::now_secs().expect("clock");
        let expired_token = format!("expired-{}", session.user_id);
        mariner_core::models::session::insert(
            &db.handle,
            &mariner_core::NewSession {
                id: mariner_core::SessionId::new(),
                token: expired_token.clone(),
                user_id: session.user_id,
                created_at: now - 7200,
                expires_at: now - 1,
            },
        )
        .await
        .expect("insert expired session");
        let app = test_app(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/auth/me")
                    .header("authorization", format!("Bearer {expired_token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), axum::http::StatusCode::UNAUTHORIZED);
        let body = res.into_body().collect().await.unwrap().to_bytes();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(json["code"], "unauthorized");
    }

    #[tokio::test]
    async fn me_with_revoked_bearer_token_returns_401() {
        let (state, token, _db) = crate::test_helpers::authenticated_test_state().await;
        let app = test_app(state);

        let logout = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/auth/logout")
                    .header("authorization", format!("Bearer {token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(logout.status(), axum::http::StatusCode::OK);

        let res = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/auth/me")
                    .header("authorization", format!("Bearer {token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), axum::http::StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn me_rejects_malformed_bearer_without_falling_back_to_cookie() {
        let (state, token, _db) = crate::test_helpers::authenticated_test_state().await;
        let app = test_app(state);

        for header in ["Bearer", "Bearer ", "Bearer not-a-session"] {
            let res = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method("GET")
                        .uri("/api/v1/auth/me")
                        .header("authorization", header)
                        .header("cookie", format!("mariner_session={token}"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();

            assert_eq!(
                res.status(),
                axum::http::StatusCode::UNAUTHORIZED,
                "malformed Bearer header '{header}' must not fall back to the cookie"
            );
        }
    }

    #[tokio::test]
    async fn me_allows_cookie_when_authorization_is_non_bearer() {
        let (state, token, _db) = crate::test_helpers::authenticated_test_state().await;
        let app = test_app(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/auth/me")
                    .header("authorization", "Basic dXNlcjpwYXNz")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(
            res.status(),
            axum::http::StatusCode::OK,
            "a non-Bearer Authorization scheme must fall back to the cookie"
        );
    }
}
