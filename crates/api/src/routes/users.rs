//! User management endpoints (MAR-033): admin-invite flow, user listing,
//! deletion, and per-user library access grants.
//!
//! All mutating endpoints require an admin session. Read endpoints are
//! available to any authenticated user for their own data, and to admins
//! for all users.

use crate::error::ApiError;
use crate::error::ErrorBody;
use crate::middleware::AuthUser;
use crate::routes::dto;
use axum::extract::{Path, State};
use axum::routing::get;
use axum::{Json, Router};
use mariner_core::domain::{LibraryId, UserId};
use mariner_core::models::ModelError;
use serde::Deserialize;
use utoipa::ToSchema;

/// Routes for `/api/v1/users/*`.
pub fn router() -> Router<crate::AppState> {
    Router::new()
        .route("/api/v1/users", get(list_users).post(create_user))
        .route(
            "/api/v1/users/:id",
            get(get_user).put(update_user).delete(delete_user),
        )
        .route(
            "/api/v1/users/:id/libraries",
            get(get_user_libraries).put(set_user_libraries),
        )
}

// ── DTOs ───────────────────────────────────────────────────────────────────

#[derive(Debug, Deserialize, ToSchema)]
pub(crate) struct CreateUserRequest {
    username: String,
    password: String,
    #[serde(default)]
    display_name: Option<String>,
    #[serde(default)]
    is_admin: bool,
}

/// Full-replace body for `PUT /users/{id}`: every field is set to the
/// provided value; `null` clears it (MAR-033 profile + MAR-034 parental
/// controls).
#[derive(Debug, Deserialize, ToSchema)]
pub(crate) struct UpdateUserRequest {
    /// New display name (`null` clears it).
    display_name: Option<String>,
    /// New admin flag.
    is_admin: bool,
    /// New max content rating (`null` clears the restriction). Must be a
    /// known rating string (G, PG, PG-13, R, NC-17, TV-Y, TV-Y7, TV-G,
    /// TV-PG, TV-14, TV-MA).
    max_content_rating: Option<String>,
    /// New parental-control PIN (`null` clears it). 4–8 digits; stored
    /// hashed, never in cleartext.
    pin: Option<String>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub(crate) struct SetLibrariesRequest {
    library_ids: Vec<String>,
}

// ── Helpers ────────────────────────────────────────────────────────────────

/// Require that `auth` is an admin, returning 403 if not.
fn require_admin(auth: &AuthUser) -> Result<(), ApiError> {
    if !auth.is_admin() {
        return Err(ApiError::Model(ModelError::InsufficientPermissions));
    }
    Ok(())
}

// ── Handlers ───────────────────────────────────────────────────────────────

/// List all users. Admin only.
#[utoipa::path(
    get,
    path = "/api/v1/users",
    responses(
        (status = 200, description = "User list", body = Vec<dto::UserResponse>),
        (status = 401, description = "Authentication required"),
        (status = 403, description = "Admin only"),
        (status = 500, description = "Internal server error"),
    ),
    tag = "users"
)]
async fn list_users(
    State(state): State<crate::AppState>,
    auth: AuthUser,
) -> Result<Json<Vec<dto::UserResponse>>, ApiError> {
    require_admin(&auth)?;

    let users = state.user_service.list_users().await?;
    let dtos: Vec<dto::UserResponse> = users.iter().map(dto::UserResponse::from_user).collect();
    Ok(Json(dtos))
}

/// Create a new user account (admin-invite flow, MAR-033). Admin only.
#[utoipa::path(
    post,
    path = "/api/v1/users",
    responses(
        (status = 201, description = "User created", body = dto::UserResponse),
        (status = 401, description = "Authentication required"),
        (status = 403, description = "Admin only"),
        (status = 500, description = "Internal server error"),
    ),
    tag = "users"
)]
async fn create_user(
    State(state): State<crate::AppState>,
    auth: AuthUser,
    Json(req): Json<CreateUserRequest>,
) -> Result<(axum::http::StatusCode, Json<dto::UserResponse>), ApiError> {
    require_admin(&auth)?;

    let user = state
        .user_service
        .create_user(
            &req.username,
            &req.password,
            req.display_name.as_deref(),
            req.is_admin,
        )
        .await?;

    Ok((
        axum::http::StatusCode::CREATED,
        Json(dto::UserResponse::from_user(&user)),
    ))
}

/// Get a single user by id. Admin or self only.
#[utoipa::path(
    get,
    path = "/api/v1/users/{id}",
    responses(
        (status = 200, description = "User detail", body = dto::UserResponse),
        (status = 401, description = "Authentication required"),
        (status = 403, description = "Not authorized to view this user"),
        (status = 404, description = "User not found"),
        (status = 422, description = "Invalid id", body = ErrorBody),
        (status = 500, description = "Internal server error"),
    ),
    tag = "users"
)]
async fn get_user(
    State(state): State<crate::AppState>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<Json<dto::UserResponse>, ApiError> {
    let target_id = UserId::parse_str(&id)?;

    // Allow admins to see any user, and users to see themselves.
    if !auth.is_admin() && auth.id() != target_id {
        return Err(ApiError::Model(ModelError::InsufficientPermissions));
    }

    let user = state.user_service.find_by_id(target_id).await?;
    Ok(Json(dto::UserResponse::from_user(&user)))
}

/// Update a user's profile and parental-control settings (MAR-033/034).
/// Admin only. Full-replace semantics: every field is set to the provided
/// value; `null` clears it. The PIN is stored as an Argon2id hash.
#[utoipa::path(
    put,
    path = "/api/v1/users/{id}",
    request_body = UpdateUserRequest,
    responses(
        (status = 200, description = "User updated", body = dto::UserResponse),
        (status = 401, description = "Authentication required"),
        (status = 403, description = "Admin only"),
        (status = 404, description = "User not found"),
        (status = 422, description = "Invalid max_content_rating or pin"),
        (status = 500, description = "Internal server error"),
    ),
    tag = "users"
)]
async fn update_user(
    State(state): State<crate::AppState>,
    auth: AuthUser,
    Path(id): Path<String>,
    Json(req): Json<UpdateUserRequest>,
) -> Result<Json<dto::UserResponse>, ApiError> {
    require_admin(&auth)?;

    let target_id = UserId::parse_str(&id)?;
    let user = state
        .user_service
        .update_user(
            target_id.clone(),
            req.display_name.as_deref(),
            req.is_admin,
            req.max_content_rating.as_deref(),
            req.pin.as_deref(),
        )
        .await?;

    tracing::info!(
        updated_by = %auth.id(),
        updated_user = %target_id,
        "user account updated"
    );

    Ok(Json(dto::UserResponse::from_user(&user)))
}

/// Delete a user account. Admin only.
#[utoipa::path(
    delete,
    path = "/api/v1/users/{id}",
    responses(
        (status = 200, description = "User deleted"),
        (status = 401, description = "Authentication required"),
        (status = 403, description = "Admin only"),
        (status = 404, description = "User not found"),
        (status = 422, description = "Invalid id", body = ErrorBody),
        (status = 500, description = "Internal server error"),
    ),
    tag = "users"
)]
async fn delete_user(
    State(state): State<crate::AppState>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    require_admin(&auth)?;

    let target_id = UserId::parse_str(&id)?;

    // Clean up sessions first (library grants cascade via FK).
    state
        .auth_service
        .destroy_user_sessions(target_id.clone())
        .await?;

    state.user_service.delete_user(target_id.clone()).await?;

    tracing::info!(
        deleted_by = %auth.id(),
        deleted_user = %target_id,
        "user account deleted"
    );

    Ok(Json(serde_json::json!({"status": "deleted"})))
}

/// Get the library IDs a user has access to. Admin or self.
#[utoipa::path(
    get,
    path = "/api/v1/users/{id}/libraries",
    responses(
        (status = 200, description = "Library access list", body = Vec<String>),
        (status = 401, description = "Authentication required"),
        (status = 403, description = "Not authorized"),
        (status = 404, description = "User not found"),
        (status = 422, description = "Invalid id", body = ErrorBody),
        (status = 500, description = "Internal server error"),
    ),
    tag = "users"
)]
async fn get_user_libraries(
    State(state): State<crate::AppState>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<Json<Vec<String>>, ApiError> {
    let target_id = UserId::parse_str(&id)?;

    if !auth.is_admin() && auth.id() != target_id {
        return Err(ApiError::Model(ModelError::InsufficientPermissions));
    }

    let _user = state.user_service.find_by_id(target_id.clone()).await?;

    let libs = state.user_service.user_libraries(target_id).await?;
    Ok(Json(libs.into_iter().map(|l| l.to_string()).collect()))
}

/// Replace a user's library access list. Admin only.
#[utoipa::path(
    put,
    path = "/api/v1/users/{id}/libraries",
    responses(
        (status = 200, description = "Library access updated"),
        (status = 401, description = "Authentication required"),
        (status = 403, description = "Admin only"),
        (status = 404, description = "User not found"),
        (status = 422, description = "Invalid id", body = ErrorBody),
        (status = 500, description = "Internal server error"),
    ),
    tag = "users"
)]
async fn set_user_libraries(
    State(state): State<crate::AppState>,
    auth: AuthUser,
    Path(id): Path<String>,
    Json(req): Json<SetLibrariesRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    require_admin(&auth)?;

    let target_id = UserId::parse_str(&id)?;
    let lib_ids: Vec<LibraryId> = req
        .library_ids
        .into_iter()
        .map(|s| LibraryId::parse_str(&s))
        .collect::<Result<Vec<_>, _>>()?;

    state
        .user_service
        .set_libraries(target_id, &lib_ids)
        .await?;

    Ok(Json(serde_json::json!({"status": "updated"})))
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

    async fn test_state_with_admin() -> (crate::AppState, String, mariner_core::test_support::TestDb)
    {
        let db = mariner_core::test_support::test_db().await;
        let user = mariner_core::test_support::seed_user(&db.handle, &db.pool, "admin", true).await;
        let session = mariner_core::test_support::seed_session(&db.pool, &user.id).await;
        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);

        (state, session.token, db)
    }

    fn test_app(state: crate::AppState) -> axum::Router {
        router().with_state(state)
    }

    #[tokio::test]
    async fn admin_can_create_standard_user() {
        let (state, token, _db) = test_state_with_admin().await;
        let app = test_app(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/users")
                    .header("cookie", format!("mariner_session={token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({"username": "bob", "password": "bobpass1", "display_name": "Bob"})
                            .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), axum::http::StatusCode::CREATED);

        let body = res.into_body().collect().await.unwrap().to_bytes();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(json["username"], "bob");
        assert_eq!(json["is_admin"], false);
    }

    #[tokio::test]
    async fn standard_user_cannot_create_users() {
        let db = mariner_core::test_support::test_db().await;
        let admin =
            mariner_core::test_support::seed_user(&db.handle, &db.pool, "admin", true).await;
        let _admin_session = mariner_core::test_support::seed_session(&db.pool, &admin.id).await;
        let std_user =
            mariner_core::test_support::seed_user(&db.handle, &db.pool, "bob", false).await;
        let bob_session = mariner_core::test_support::seed_session(&db.pool, &std_user.id).await;
        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);

        let app = test_app(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/users")
                    .header("cookie", format!("mariner_session={}", bob_session.token))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({"username": "evil", "password": "evilpass1"}).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(
            res.status(),
            axum::http::StatusCode::FORBIDDEN,
            "standard user should not be able to create accounts"
        );
    }

    #[tokio::test]
    async fn admin_can_list_users() {
        let (state, token, _db) = test_state_with_admin().await;
        let app = test_app(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/users")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), axum::http::StatusCode::OK);

        let body = res.into_body().collect().await.unwrap().to_bytes();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert!(!json.as_array().unwrap().is_empty());
    }

    #[tokio::test]
    async fn standard_user_cannot_list_users() {
        let db = mariner_core::test_support::test_db().await;
        let admin =
            mariner_core::test_support::seed_user(&db.handle, &db.pool, "admin", true).await;
        let _admin_session = mariner_core::test_support::seed_session(&db.pool, &admin.id).await;
        let std_user =
            mariner_core::test_support::seed_user(&db.handle, &db.pool, "bob", false).await;
        let bob_session = mariner_core::test_support::seed_session(&db.pool, &std_user.id).await;
        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);

        let app = test_app(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/users")
                    .header("cookie", format!("mariner_session={}", bob_session.token))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), axum::http::StatusCode::FORBIDDEN);
    }
}
