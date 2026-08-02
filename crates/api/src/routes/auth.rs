//! Authentication endpoints — login, logout, first-run registration (MAR-032).
//!
//! Session tokens are set as `HttpOnly` cookies (`mariner_session`) so
//! browsers send them automatically on subsequent requests. The response
//! body also includes the token for API clients that prefer explicit auth.

use crate::error::ApiError;
use crate::middleware::AuthUser;
use crate::routes::dto;
use axum::extract::State;
use axum::http::header;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use utoipa::ToSchema;

/// Session cookie name — client must send this on authenticated requests.
pub const SESSION_COOKIE: &str = "mariner_session";

/// Routes for `/api/v1/auth/*`.
pub fn router() -> Router<crate::AppState> {
    Router::new()
        .route("/api/v1/auth/login", post(login))
        .route("/api/v1/auth/logout", post(logout))
        .route("/api/v1/auth/register", post(register))
        .route("/api/v1/auth/me", get(me))
}

// ── Request DTOs ───────────────────────────────────────────────────────────

#[derive(Debug, Deserialize, ToSchema)]
struct LoginRequest {
    username: String,
    password: String,
}

#[derive(Debug, Deserialize, ToSchema)]
struct RegisterRequest {
    username: String,
    password: String,
    #[serde(default)]
    display_name: Option<String>,
}

// ── Response DTOs ──────────────────────────────────────────────────────────

#[derive(Debug, serde::Serialize, ToSchema)]
struct AuthResponse {
    user: dto::UserResponse,
    token: String,
}

impl AuthResponse {
    fn new(user: &mariner_core::models::User, token: &str) -> Self {
        Self {
            user: dto::UserResponse::from_user(user),
            token: token.to_owned(),
        }
    }
}

// ── Handlers ───────────────────────────────────────────────────────────────

/// Authenticate with username + password. On success, creates a session and
/// returns the token both in the response body and as an HttpOnly cookie.
#[utoipa::path(
    post,
    path = "/api/v1/auth/login",
    responses(
        (status = 200, description = "Login successful", body = AuthResponse),
        (status = 401, description = "Invalid credentials"),
        (status = 500, description = "Internal server error"),
    ),
    tag = "auth"
)]
async fn login(
    State(state): State<crate::AppState>,
    Json(req): Json<LoginRequest>,
) -> Result<
    (
        axum::http::StatusCode,
        [(header::HeaderName, header::HeaderValue); 1],
        Json<AuthResponse>,
    ),
    ApiError,
> {
    let user = state
        .user_service
        .verify_credentials(&req.username, &req.password)
        .await?;

    let token = state.auth_service.create_session(user.id).await?;

    tracing::info!(user_id = %user.id, username = %user.username, "user logged in");

    let response = AuthResponse::new(&user, &token);

    // Set the session cookie for browser-based clients.
    // HttpOnly prevents JS access; SameSite=Lax allows the cookie on
    // same-site GET navigations while blocking cross-site POST.
    Ok((
        axum::http::StatusCode::OK,
        [set_cookie_header(
            &token,
            state.auth_service.session_expiry_seconds(),
        )],
        Json(response),
    ))
}

/// Set-Cookie header builder — used by login and register to set the session
/// cookie on the response.
fn set_cookie_header(
    token: &str,
    max_age_seconds: i64,
) -> (header::HeaderName, header::HeaderValue) {
    let cookie = format!(
        "{SESSION_COOKIE}={token}; HttpOnly; Secure; SameSite=Lax; Path=/; Max-Age={max_age_seconds}",
    );
    (
        header::SET_COOKIE,
        header::HeaderValue::from_str(&cookie).expect("cookie value should be valid ASCII"),
    )
}

/// Destroy the current session (logout). No-op if no session is present.
#[utoipa::path(
    post,
    path = "/api/v1/auth/logout",
    responses(
        (status = 200, description = "Logged out"),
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

/// First-run registration — creates the initial admin account. Only succeeds
/// when no users exist yet (MAR-032). After the first admin is created, this
/// endpoint returns 403.
#[utoipa::path(
    post,
    path = "/api/v1/auth/register",
    responses(
        (status = 201, description = "First admin created", body = AuthResponse),
        (status = 403, description = "Registration is closed"),
        (status = 500, description = "Internal server error"),
    ),
    tag = "auth"
)]
async fn register(
    State(state): State<crate::AppState>,
    Json(req): Json<RegisterRequest>,
) -> Result<
    (
        axum::http::StatusCode,
        [(header::HeaderName, header::HeaderValue); 1],
        Json<AuthResponse>,
    ),
    ApiError,
> {
    let user = state
        .user_service
        .register_first_admin(&req.username, &req.password, req.display_name.as_deref())
        .await?;

    let token = state.auth_service.create_session(user.id).await?;

    tracing::info!(user_id = %user.id, username = %user.username, "first admin registered");

    let response = AuthResponse::new(&user, &token);

    Ok((
        axum::http::StatusCode::CREATED,
        [set_cookie_header(
            &token,
            state.auth_service.session_expiry_seconds(),
        )],
        Json(response),
    ))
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
    Ok(Json(dto::UserResponse::from_user(&auth.user)))
}

// ── Tests ──────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use http_body_util::BodyExt;
    use serde_json::json;
    use tower::util::ServiceExt;

    /// Create an AppState backed by an in-memory SQLite pool with migrations.
    async fn test_state() -> crate::AppState {
        let pool = mariner_core::test_support::test_pool().await;
        crate::AppState::new(pool, None)
    }

    /// Build a test app with all auth routes.
    fn test_app(state: crate::AppState) -> axum::Router {
        router().with_state(state)
    }

    #[tokio::test]
    async fn first_run_register_creates_admin() {
        let state = test_state().await;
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
        // Token should be a non-empty string.
        assert!(!json["token"].as_str().unwrap().is_empty());
    }

    #[tokio::test]
    async fn second_register_is_rejected() {
        let pool = mariner_core::test_support::test_pool().await;
        let state = crate::AppState::new(pool, None);
        // Register the first admin through the service directly so we can
        // test the endpoint's rejection.
        let _ = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .expect("pre-register admin");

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
        let pool = mariner_core::test_support::test_pool().await;
        let state = crate::AppState::new(pool, None);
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
        let pool = mariner_core::test_support::test_pool().await;
        let state = crate::AppState::new(pool, None);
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
        let pool = mariner_core::test_support::test_pool().await;
        let state = crate::AppState::new(pool, None);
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
        let pool = mariner_core::test_support::test_pool().await;
        let state = crate::AppState::new(pool, None);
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
        let pool = mariner_core::test_support::test_pool().await;
        let state = crate::AppState::new(pool, None);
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
}
