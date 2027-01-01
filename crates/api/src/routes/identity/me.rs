//! Self-service `me` endpoints — the caller's own profile, preferences,
//! password, watch stats, and sessions. Everything is scoped to the
//! authenticated account and takes no target id from the path.

use crate::error::ApiError;
use crate::error::ErrorBody;
use crate::middleware::AuthUser;
use crate::routes::dto;
use crate::routes::dto::PageResponse;
use crate::routes::pagination::PaginationParams;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, put};
use axum::{Json, Router};
use serde::Deserialize;
use utoipa::ToSchema;

/// Routes for `/api/v1/me/*`.
pub fn router() -> Router<crate::AppState> {
    Router::new()
        .route("/api/v1/me/profile", put(update_profile))
        .route("/api/v1/me/theme", put(set_theme))
        .route("/api/v1/me/password", put(change_password))
        .route("/api/v1/me/preferences", get(get_preferences))
        .route(
            "/api/v1/me/preferences/:key",
            put(set_preference).delete(reset_preference),
        )
        .route("/api/v1/me/stats", get(get_stats))
        .route("/api/v1/me/sessions/page", get(list_own_sessions_page))
        .route(
            "/api/v1/me/sessions",
            get(list_own_sessions).delete(logout_everywhere),
        )
        .route(
            "/api/v1/me/sessions/:id",
            axum::routing::delete(revoke_own_session),
        )
}

/// End all sessions for this account, including this request's session. Retain device records.
#[utoipa::path(delete, path = "/api/v1/me/sessions", tag = "me",
    params(("X-Mariner-Expected-User" = String, Header, description = "Account ID displayed at confirmation. Refresh the account and reconfirm on conflict.")),
    responses((status = 204, description = "Signed out everywhere"), (status = 401, body = ErrorBody),
              (status = 409, description = "Missing or mismatched account confirmation", body = ErrorBody),
              (status = 500, body = ErrorBody), (status = 503, body = ErrorBody)))]
async fn logout_everywhere(
    auth: AuthUser,
    State(state): State<crate::AppState>,
    headers: HeaderMap,
) -> Result<StatusCode, ApiError> {
    let expected = headers
        .get("x-mariner-expected-user")
        .and_then(|v| v.to_str().ok());
    if expected != Some(auth.id().as_str()) {
        return Err(ApiError::Conflict("Account changed. Confirm again.".into()));
    }
    state.auth_service.destroy_user_sessions(auth.id()).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize, ToSchema)]
pub(crate) struct UpdateProfileRequest {
    display_name: String,
    /// Built-in avatar key; `null` clears the avatar (renders initials).
    avatar_key: Option<String>,
}

/// No `Debug`: the fields are plaintext credentials and must never be
/// rendered into a log line or panic dump by accident.
#[derive(Deserialize, ToSchema)]
pub(crate) struct ChangePasswordRequest {
    current_password: String,
    new_password: String,
}

#[derive(Debug, Deserialize, ToSchema)]
pub(crate) struct UpdatePreferenceRequest {
    value: serde_json::Value,
}

/// Update the caller's own profile (name and avatar). The persona kind and
/// the content ceiling are admin-controlled and cannot be changed here.
#[utoipa::path(
    put,
    path = "/api/v1/me/profile",
    request_body = UpdateProfileRequest,
    responses(
        (status = 200, description = "Profile updated", body = dto::ProfileResponse),
        (status = 401, description = "Authentication required"),
        (status = 422, description = "Invalid avatar key", body = ErrorBody),
    ),
    tag = "me"
)]
async fn update_profile(
    State(state): State<crate::AppState>,
    auth: AuthUser,
    Json(req): Json<UpdateProfileRequest>,
) -> Result<Json<dto::ProfileResponse>, ApiError> {
    let profile = state
        .profile_service
        .update_own_profile(
            auth.profile.id.clone(),
            auth.id(),
            &req.display_name,
            req.avatar_key.as_deref(),
        )
        .await?;
    Ok(Json(dto::ProfileResponse::from_profile(&profile)))
}

/// Choose the caller's own appearance theme. `null` clears the override and
/// falls back to the persona preset / system default.
#[derive(Debug, Deserialize, ToSchema)]
pub(crate) struct UpdateThemeRequest {
    /// Catalog theme id, or `null` to use the persona/system default.
    theme_id: Option<String>,
}

/// Set the caller's per-user theme override.
#[utoipa::path(
    put,
    path = "/api/v1/me/theme",
    request_body = UpdateThemeRequest,
    responses(
        (status = 200, description = "Theme selection saved", body = dto::ProfileResponse),
        (status = 401, description = "Authentication required"),
        (status = 404, description = "Profile not found"),
        (status = 422, description = "Unknown or unresolvable theme", body = ErrorBody),
        (status = 500, description = "Database failure"),
    ),
    tag = "me"
)]
async fn set_theme(
    State(state): State<crate::AppState>,
    auth: AuthUser,
    Json(req): Json<UpdateThemeRequest>,
) -> Result<Json<dto::ProfileResponse>, ApiError> {
    let profile = state
        .theme_service
        .select_for_profile(auth.profile.id.clone(), auth.id(), req.theme_id.as_deref())
        .await?;
    Ok(Json(dto::ProfileResponse::from_profile(&profile)))
}

/// Change the caller's password. Proving the current password is required;
/// the change revokes every other session (the owner evicting anyone else)
/// while keeping the current one signed in.
#[utoipa::path(
    put,
    path = "/api/v1/me/password",
    request_body = ChangePasswordRequest,
    responses(
        (status = 200, description = "Password changed", body = dto::ChangePasswordResponse),
        (status = 401, description = "Current password is incorrect"),
        (status = 422, description = "New password too short", body = ErrorBody),
        (status = 429, description = "Too many attempts — retry later"),
    ),
    tag = "me"
)]
async fn change_password(
    State(state): State<crate::AppState>,
    auth: AuthUser,
    client_ip: crate::middleware::ClientIpExtractor,
    Json(req): Json<ChangePasswordRequest>,
) -> Result<Json<dto::ChangePasswordResponse>, ApiError> {
    check_rate_limit(&state, &client_ip, &auth.user.username)?;

    // One service-owned use case: verify, re-hash, and revoke the account's
    // other sessions while keeping the caller signed in.
    let revoked = state
        .user_service
        .change_password_and_revoke_sessions(
            auth.id(),
            &req.current_password,
            &req.new_password,
            &auth.session_token,
        )
        .await?;
    tracing::info!(user_id = %auth.id(), revoked, "password changed");

    Ok(Json(dto::ChangePasswordResponse::changed()))
}

/// Every registered preference for the caller's profile, with its effective
/// value and where it came from.
#[utoipa::path(
    get,
    path = "/api/v1/me/preferences",
    responses(
        (status = 200, description = "Preference snapshot", body = dto::PreferencesResponse),
        (status = 401, description = "Authentication required"),
    ),
    tag = "me"
)]
async fn get_preferences(
    State(state): State<crate::AppState>,
    auth: AuthUser,
) -> Result<Json<dto::PreferencesResponse>, ApiError> {
    let prefs = state.profile_service.preferences(auth.profile.id).await?;
    Ok(Json(dto::PreferencesResponse {
        preferences: prefs
            .iter()
            .map(dto::PreferenceValueResponse::from_value)
            .collect(),
    }))
}

/// Persist one preference on the caller's profile. Unknown keys and invalid
/// values are rejected before anything is written.
#[utoipa::path(
    put,
    path = "/api/v1/me/preferences/{key}",
    params(
        ("key" = String, Path, description = "Dotted preference key, e.g. playback.default_volume"),
    ),
    request_body = UpdatePreferenceRequest,
    responses(
        (status = 200, description = "Preference applied", body = dto::PreferenceAppliedResponse),
        (status = 401, description = "Authentication required"),
        (status = 422, description = "Unknown key or invalid value", body = ErrorBody),
    ),
    tag = "me"
)]
async fn set_preference(
    State(state): State<crate::AppState>,
    auth: AuthUser,
    Path(key): Path<String>,
    Json(req): Json<UpdatePreferenceRequest>,
) -> Result<Json<dto::PreferenceAppliedResponse>, ApiError> {
    let applied = state
        .profile_service
        .set_preference(auth.profile.id, &key, req.value)
        .await?;
    Ok(Json(dto::PreferenceAppliedResponse::from_applied(applied)))
}

/// Reset one preference to its registry default. Idempotent.
#[utoipa::path(
    delete,
    path = "/api/v1/me/preferences/{key}",
    params(
        ("key" = String, Path, description = "Dotted preference key, e.g. playback.default_volume"),
    ),
    responses(
        (status = 200, description = "Preference reset to its default", body = dto::PreferenceAppliedResponse),
        (status = 401, description = "Authentication required"),
        (status = 422, description = "Unknown key", body = ErrorBody),
    ),
    tag = "me"
)]
async fn reset_preference(
    State(state): State<crate::AppState>,
    auth: AuthUser,
    Path(key): Path<String>,
) -> Result<Json<dto::PreferenceAppliedResponse>, ApiError> {
    let applied = state
        .profile_service
        .reset_preference(auth.profile.id, &key)
        .await?;
    Ok(Json(dto::PreferenceAppliedResponse::from_applied(applied)))
}

/// Aggregate watch stats for the caller. The existing per-user stats route is
/// admin-only; this is a thin self-scoped door onto the same service call.
#[utoipa::path(
    get,
    path = "/api/v1/me/stats",
    responses(
        (status = 200, description = "Watch stats for the caller", body = dto::UserStatsResponse),
        (status = 401, description = "Authentication required"),
    ),
    tag = "me"
)]
async fn get_stats(
    State(state): State<crate::AppState>,
    auth: AuthUser,
) -> Result<Json<dto::UserStatsResponse>, ApiError> {
    let stats = state.user_service.watch_stats(auth.id()).await?;
    Ok(Json(dto::UserStatsResponse::from_stats(&stats)))
}

/// The caller's own sessions, newest first. The raw bearer token is never
/// serialized; the opaque id is the revocation key.
#[utoipa::path(
    get,
    path = "/api/v1/me/sessions",
    responses(
        (status = 200, description = "All sessions of the caller", body = [dto::SessionResponse]),
        (status = 401, description = "Authentication required"),
    ),
    tag = "me"
)]
async fn list_own_sessions(
    State(state): State<crate::AppState>,
    auth: AuthUser,
) -> Result<Json<Vec<dto::SessionResponse>>, ApiError> {
    own_sessions(&state, auth, mariner_core::PageWindow::LEGACY_ALL)
        .await
        .map(Json)
}

/// One page of the caller's sessions.
#[utoipa::path(
    get,
    path = "/api/v1/me/sessions/page",
    params(PaginationParams),
    responses(
        (status = 200, description = "The caller's sessions", body = PageResponse<dto::SessionResponse>),
        (status = 401, description = "Authentication required"),
    ),
    tag = "me"
)]
async fn list_own_sessions_page(
    State(state): State<crate::AppState>,
    auth: AuthUser,
    Query(params): Query<PaginationParams>,
) -> Result<Json<PageResponse<dto::SessionResponse>>, ApiError> {
    let page = mariner_core::PageWindow::from(params);
    let rows = own_sessions(&state, auth, page).await?;
    Ok(Json(PageResponse::from_rows(rows, page)))
}

async fn own_sessions(
    state: &crate::AppState,
    auth: AuthUser,
    page: mariner_core::PageWindow,
) -> Result<Vec<dto::SessionResponse>, ApiError> {
    let sessions = state
        .auth_service
        .list_sessions_for_user(auth.id(), page)
        .await?;
    let current_session_id = auth.session_id;
    Ok(sessions
        .iter()
        .map(|s| dto::SessionResponse::from_session(s, &current_session_id))
        .collect())
}

/// Revoke one of the caller's own sessions by its opaque id. A foreign id is
/// a 404 — the caller cannot probe which session ids exist.
#[utoipa::path(
    delete,
    path = "/api/v1/me/sessions/{id}",
    params(
        ("id" = String, Path, description = "Opaque session id from the caller's device list"),
    ),
    responses(
        (status = 204, description = "Session revoked"),
        (status = 401, description = "Authentication required"),
        (status = 404, description = "Session not found", body = ErrorBody),
    ),
    tag = "me"
)]
async fn revoke_own_session(
    State(state): State<crate::AppState>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    state
        .auth_service
        .revoke_owned_session(mariner_core::SessionId::parse_str(&id)?, auth.id())
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Record an attempt against the per-(IP, account) limiter — the password
/// change shares the login budget so guesses cannot bypass throttling.
fn check_rate_limit(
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_helpers::{authenticated_test_state, body_json};
    use axum::body::Body;
    use axum::http::Request;
    use mariner_core::preferences::PROFILE_PREFERENCES;
    use mariner_core::test_support::{now_secs, seed_library, seed_media_item, seed_user};
    use mariner_core::{UpsertPlaybackState, playback_state};
    use tower::util::ServiceExt;

    fn test_app(state: crate::AppState) -> axum::Router {
        crate::routes::auth::router()
            .merge(router())
            .with_state(state)
    }

    async fn call(
        app: &axum::Router,
        method: &str,
        uri: &str,
        token: Option<&str>,
        body: Option<serde_json::Value>,
    ) -> (StatusCode, serde_json::Value) {
        let mut req = Request::builder().method(method).uri(uri);
        if let Some(token) = token {
            req = req.header("cookie", format!("mariner_session={token}"));
        }
        let body = match body {
            Some(value) => {
                req = req.header("content-type", "application/json");
                Body::from(value.to_string())
            }
            None => Body::empty(),
        };
        let res = app.clone().oneshot(req.body(body).unwrap()).await.unwrap();
        let status = res.status();
        if status == StatusCode::NO_CONTENT {
            return (status, serde_json::Value::Null);
        }
        (status, body_json(res).await)
    }

    #[tokio::test]
    async fn preferences_snapshot_defaults_and_requires_auth() {
        let (state, token, _db) = authenticated_test_state().await;
        let app = test_app(state);

        let (status, _) = call(&app, "GET", "/api/v1/me/preferences", None, None).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);

        let (status, body) = call(&app, "GET", "/api/v1/me/preferences", Some(&token), None).await;
        assert_eq!(status, StatusCode::OK);
        let prefs = body["preferences"].as_array().unwrap();
        assert_eq!(prefs.len(), PROFILE_PREFERENCES.len());
        assert!(prefs.iter().all(|p| p["source"] == "default"));
        assert!(
            prefs
                .iter()
                .all(|p| p["kind"].is_string() && p["section"].is_string())
        );
        // Hidden product state is readable but flagged so the settings UI never
        // renders it.
        let hidden = ["onboarding.tour_completed", "onboarding.setup_completed"];
        for key in hidden {
            let pref = prefs
                .iter()
                .find(|p| p["key"] == key)
                .unwrap_or_else(|| panic!("{key} preference is registered"));
            assert_eq!(pref["hidden"], true);
            assert_eq!(pref["value"], false);
        }
        assert!(
            prefs
                .iter()
                .filter(|p| !hidden.iter().any(|key| p["key"] == *key))
                .all(|p| p["hidden"] == false)
        );
    }

    #[tokio::test]
    async fn legacy_setup_preference_never_controls_installation_setup() {
        let (state, token, _db) = authenticated_test_state().await;
        let app = test_app(state);
        let auth = Some(token.as_str());
        let path = "/api/v1/me/preferences/onboarding.setup_completed";
        let setup = "/api/v1/admin/setup";
        let (status, body) = call(
            &app,
            "PUT",
            path,
            auth,
            Some(serde_json::json!({"value":true})),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["value"], true);
        let (_, prefs) = call(&app, "GET", "/api/v1/me/preferences", auth, None).await;
        assert!(
            prefs["preferences"]
                .as_array()
                .unwrap()
                .iter()
                .any(|p| p["key"] == "onboarding.setup_completed" && p["value"] == true)
        );
        assert_eq!(
            call(&app, "GET", setup, auth, None).await.1["setup_completed"],
            false
        );
        assert_eq!(
            call(&app, "PUT", setup, auth, None).await.0,
            StatusCode::NO_CONTENT
        );
        let (status, body) = call(&app, "DELETE", path, auth, None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["value"], false);
        assert_eq!(
            call(&app, "GET", setup, auth, None).await.1["setup_completed"],
            true
        );
    }

    #[tokio::test]
    async fn tour_completion_round_trips() {
        let (state, token, _db) = authenticated_test_state().await;
        let app = test_app(state);

        let (status, body) = call(
            &app,
            "PUT",
            "/api/v1/me/preferences/onboarding.tour_completed",
            Some(&token),
            Some(serde_json::json!({"value": true})),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["value"], true);
        assert_eq!(body["source"], "profile");

        let (status, body) = call(&app, "GET", "/api/v1/me/preferences", Some(&token), None).await;
        assert_eq!(status, StatusCode::OK);
        let tour = body["preferences"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["key"] == "onboarding.tour_completed")
            .unwrap();
        assert_eq!(tour["value"], true);

        let (status, body) = call(
            &app,
            "DELETE",
            "/api/v1/me/preferences/onboarding.tour_completed",
            Some(&token),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["value"], false);
        assert_eq!(body["source"], "default");
    }

    #[tokio::test]
    async fn preference_set_and_reset_round_trip() {
        let (state, token, _db) = authenticated_test_state().await;
        let app = test_app(state);

        let (status, body) = call(
            &app,
            "PUT",
            "/api/v1/me/preferences/playback.default_volume",
            Some(&token),
            Some(serde_json::json!({"value": 33})),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["value"], 33);
        assert_eq!(body["source"], "profile");
        assert_eq!(body["applied"], true);

        let (status, _) = call(
            &app,
            "PUT",
            "/api/v1/me/preferences/playback.default_volume",
            Some(&token),
            Some(serde_json::json!({"value": 101})),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

        let (status, _) = call(
            &app,
            "PUT",
            "/api/v1/me/preferences/nope.key",
            Some(&token),
            Some(serde_json::json!({"value": 1})),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

        let (status, body) = call(
            &app,
            "DELETE",
            "/api/v1/me/preferences/playback.default_volume",
            Some(&token),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["value"], 70);
        assert_eq!(body["source"], "default");
    }

    #[tokio::test]
    async fn update_own_profile_persists_name_and_avatar() {
        let (state, token, _db) = authenticated_test_state().await;
        let app = test_app(state);

        let (status, body) = call(
            &app,
            "PUT",
            "/api/v1/me/profile",
            Some(&token),
            Some(serde_json::json!({"display_name": "Alice", "avatar_key": "4"})),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["display_name"], "Alice");
        assert_eq!(body["avatar_key"], "4");
        assert_eq!(body["kind"], "standard", "owner cannot set the persona");

        let (status, body) = call(&app, "GET", "/api/v1/auth/me", Some(&token), None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["profile"]["display_name"], "Alice");
        assert_eq!(body["profile"]["avatar_key"], "4");

        let (status, _) = call(
            &app,
            "PUT",
            "/api/v1/me/profile",
            Some(&token),
            Some(serde_json::json!({"display_name": "Alice", "avatar_key": "../etc"})),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    }

    #[tokio::test]
    async fn password_change_verifies_current_and_revokes_other_sessions() {
        let (state, token, db) = authenticated_test_state().await;
        let app = test_app(state.clone());

        // A second live session for the same account (another device)…
        let admin = state
            .user_service
            .find_by_username("admin")
            .await
            .expect("admin exists");
        let admin_other_token = state
            .auth_service
            .create_session(admin.id)
            .await
            .expect("second admin session");
        // …and a session of a different account, which must be untouched.
        let other = seed_user(&db.handle, "other", false).await;
        let other_token = state
            .auth_service
            .create_session(other.id)
            .await
            .expect("other account session");

        let (status, _) = call(
            &app,
            "PUT",
            "/api/v1/me/password",
            Some(&token),
            Some(serde_json::json!({"current_password": "wrong", "new_password": "newpass12"})),
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);

        let (status, _) = call(
            &app,
            "PUT",
            "/api/v1/me/password",
            Some(&token),
            Some(serde_json::json!({"current_password": "password", "new_password": "short"})),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

        let (status, body) = call(
            &app,
            "PUT",
            "/api/v1/me/password",
            Some(&token),
            Some(serde_json::json!({"current_password": "password", "new_password": "newpass12"})),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["status"], "password_changed");

        assert!(
            state
                .user_service
                .verify_credentials("admin", "newpass12")
                .await
                .is_ok()
        );
        assert!(
            state
                .user_service
                .verify_credentials("admin", "password")
                .await
                .is_err()
        );

        // The caller's session survives, the other device is revoked, and
        // another account's session is untouched.
        let (status, _) = call(&app, "GET", "/api/v1/auth/me", Some(&token), None).await;
        assert_eq!(status, StatusCode::OK);
        let (status, _) = call(
            &app,
            "GET",
            "/api/v1/auth/me",
            Some(&admin_other_token),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        let (status, _) = call(&app, "GET", "/api/v1/auth/me", Some(&other_token), None).await;
        assert_eq!(
            status,
            StatusCode::OK,
            "another account's session must survive a password change"
        );
    }

    #[tokio::test]
    async fn self_stats_are_locked_to_the_caller() {
        let (state, admin_token, db) = authenticated_test_state().await;
        let viewer = seed_user(&db.handle, "viewer", false).await;
        let viewer_token = state
            .auth_service
            .create_session(viewer.id.clone())
            .await
            .unwrap();

        let lib = seed_library(&db.handle, "Movies", mariner_core::LibraryType::Movie, "").await;
        let item = seed_media_item(&db.handle, &lib.id, "/m/a.mkv").await;
        playback_state::upsert(
            &db.pool,
            &db.handle,
            &UpsertPlaybackState {
                user_id: viewer.id.clone(),
                media_item_id: item.id.clone(),
                position_seconds: 10.0,
                duration_seconds: 120.0,
                completion: mariner_core::CompletionUpdate::Set(true),
                updated_at: now_secs(),
            },
        )
        .await
        .unwrap();

        let app = test_app(state);

        let (status, body) = call(&app, "GET", "/api/v1/me/stats", Some(&viewer_token), None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["total_completed_items"], 1);

        // The admin's stats are empty: the handler only reads auth.id, so a
        // query id cannot redirect it.
        let (status, body) = call(
            &app,
            "GET",
            &format!("/api/v1/me/stats?id={}", viewer.id),
            Some(&admin_token),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["total_completed_items"], 0);
    }

    #[tokio::test]
    async fn own_sessions_list_and_revoke_only_yours() {
        let (state, _admin_token, db) = authenticated_test_state().await;
        let viewer = seed_user(&db.handle, "viewer", false).await;
        let first = state
            .auth_service
            .create_session(viewer.id.clone())
            .await
            .unwrap();
        let second = state
            .auth_service
            .create_session(viewer.id.clone())
            .await
            .unwrap();

        let app = test_app(state.clone());

        let (status, body) = call(&app, "GET", "/api/v1/me/sessions", Some(&first), None).await;
        assert_eq!(status, StatusCode::OK);
        let sessions = body.as_array().unwrap();
        assert_eq!(sessions.len(), 2, "only the caller's sessions");
        for (index, expected) in sessions.iter().enumerate() {
            let path = format!("/api/v1/me/sessions/page?offset={index}&limit=1");
            let (status, page) = call(&app, "GET", &path, Some(&first), None).await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(page["items"], serde_json::json!([expected]));
            assert_eq!(page["has_more"], index == 0);
        }
        assert!(
            sessions
                .iter()
                .all(|s| s["user_id"] == viewer.id.to_string())
        );
        let current = sessions
            .iter()
            .find(|s| s["is_current"].as_bool() == Some(true))
            .expect("one session is current");

        let other_id = sessions
            .iter()
            .find(|s| s["id"] != current["id"])
            .and_then(|s| s["id"].as_str())
            .unwrap()
            .to_owned();
        let (status, _) = call(
            &app,
            "DELETE",
            &format!("/api/v1/me/sessions/{other_id}"),
            Some(&first),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        assert!(state.auth_service.validate_session(&second).await.is_err());

        // A foreign/unknown session id is a 404, not a 403.
        let (status, _) = call(
            &app,
            "DELETE",
            "/api/v1/me/sessions/00000000-0000-4000-8000-000000000000",
            Some(&first),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }
}
