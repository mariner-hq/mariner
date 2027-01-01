//! User management endpoints — admin-invite flow, user listing, deletion,
//! and per-user library access grants. Mutations require an admin; reads are
//! open to the user themselves and to admins.

use crate::error::ApiError;
use crate::error::ErrorBody;
use crate::middleware::{AuthUser, require_admin};
use crate::routes::dto;
use axum::extract::{Path, State};
use axum::routing::get;
use axum::{Json, Router};
use mariner_core::ModelError;
use mariner_core::ProfileKind;
use mariner_core::services::{CreateUserParams, ServiceError, UpdateUserParams};
use mariner_core::{LibraryId, UserId};
use serde::Deserialize;
use utoipa::ToSchema;

/// Parse a persona-kind token from an admin request; an unknown token is a
/// 422 (the same mapping as a profile validation failure).
fn parse_kind(raw: &str) -> Result<ProfileKind, ApiError> {
    ProfileKind::parse(raw).map_err(|e| ApiError::from(ServiceError::Profile(e)))
}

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
        .route("/api/v1/users/:id/stats", get(get_user_stats))
}

/// No `Debug`: carries a plaintext credential.
#[derive(Deserialize, ToSchema)]
pub(crate) struct CreateUserRequest {
    username: String,
    password: String,
    #[serde(default)]
    display_name: Option<String>,
    #[serde(default)]
    is_admin: bool,
    /// Persona kind: "standard" | "kid" | "grandparent". Defaults to
    /// "standard".
    #[serde(default)]
    kind: Option<String>,
    /// Built-in avatar key; omitted/null renders initials.
    #[serde(default)]
    avatar_key: Option<String>,
}

/// Body for `PUT /users/{id}`. `display_name`, `is_admin`, `max_content_rating`
/// and `pin` are full-replace (`null` clears); `kind` and `avatar_key`
/// **preserve** the current value when omitted (the owner clears an avatar from
/// `/me/profile`). The PIN is hashed before storage. No `Debug`: carries a
/// plaintext PIN.
#[derive(Deserialize, ToSchema)]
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
    /// New persona kind. Omitted leaves the current kind unchanged.
    #[serde(default)]
    kind: Option<String>,
    /// New built-in avatar key. Omitted leaves the current avatar unchanged.
    #[serde(default)]
    avatar_key: Option<String>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub(crate) struct SetLibrariesRequest {
    library_ids: Vec<String>,
}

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

    let users = state.user_service.admin_directory().await?;
    Ok(Json(
        users.iter().map(dto::UserResponse::from_listing).collect(),
    ))
}

/// Create a new user account (admin-invite flow). Admin only.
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

    // Validate the persona kind before any write, so a bad token leaves no half-created account.
    let kind = match req.kind.as_deref() {
        Some(raw) => parse_kind(raw)?,
        None => ProfileKind::Standard,
    };
    let (user, profile) = state
        .user_service
        .create_user_with_profile(CreateUserParams {
            username: req.username,
            password: req.password,
            display_name: req.display_name,
            is_admin: req.is_admin,
            kind,
            avatar_key: req.avatar_key,
        })
        .await?;

    Ok((
        axum::http::StatusCode::CREATED,
        Json(dto::UserResponse::from_user_and_profile(&user, &profile)),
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

    if !auth.is_admin() && auth.id() != target_id {
        return Err(ApiError::Model(ModelError::InsufficientPermissions));
    }

    let (user, profile) = state
        .user_service
        .find_by_id_with_profile(target_id)
        .await?;
    Ok(Json(dto::UserResponse::from_user_and_profile(
        &user, &profile,
    )))
}

/// Update a user's profile and parental-control settings.
/// Admin only. `display_name`/`is_admin`/`max_content_rating`/`pin` are
/// full-replace; `kind`/`avatar_key` preserve the current value when omitted.
/// The PIN is stored as an Argon2id hash.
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
    let kind = req.kind.as_deref().map(parse_kind).transpose()?;
    let (user, profile) = state
        .user_service
        .update_user_with_profile(
            target_id.clone(),
            UpdateUserParams {
                display_name: req.display_name,
                is_admin: req.is_admin,
                max_content_rating: req.max_content_rating,
                pin: req.pin,
                kind,
                avatar_key: req.avatar_key,
            },
        )
        .await?;

    tracing::info!(
        updated_by = %auth.id(),
        updated_user = %target_id,
        "user account updated"
    );

    Ok(Json(dto::UserResponse::from_user_and_profile(
        &user, &profile,
    )))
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

    // Self-deletion is refused server-side even though the frontend hides the
    // button; the service also refuses deleting the last admin.
    if target_id == auth.id() {
        return Err(ApiError::Conflict(
            "you cannot delete your own account — ask another admin".to_owned(),
        ));
    }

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

    Ok(Json(serde_json::json!({ "status": "updated" })))
}

/// Rich watch stats for one user — the user-detail Stats tab. Admin only.
#[utoipa::path(
    get,
    path = "/api/v1/users/{id}/stats",
    responses(
        (status = 200, description = "Watch stats", body = dto::AdminUserStatsResponse),
        (status = 401, description = "Authentication required"),
        (status = 403, description = "Admin only"),
        (status = 404, description = "User not found"),
        (status = 422, description = "Invalid id", body = ErrorBody),
    ),
    tag = "users"
)]
async fn get_user_stats(
    State(state): State<crate::AppState>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<Json<dto::AdminUserStatsResponse>, ApiError> {
    require_admin(&auth)?;

    let target_id = UserId::parse_str(&id)?;
    let stats = state.user_service.admin_watch_stats(target_id).await?;
    Ok(Json(dto::AdminUserStatsResponse::from_admin_stats(&stats)))
}

#[cfg(test)]
mod stats_tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use http_body_util::BodyExt;
    use mariner_core::LibraryType;
    use mariner_core::test_support::{now_secs, seed_library};
    use mariner_core::{self, NewMediaItem};
    use tower::util::ServiceExt;

    #[tokio::test]
    async fn user_stats_requires_admin_and_returns_totals() {
        let (state, token, _db) = crate::test_helpers::authenticated_test_state().await;
        let standard = mariner_core::test_support::seed_user(&_db.handle, "standard", false).await;
        let standard_token = state
            .auth_service
            .create_session(standard.id.clone())
            .await
            .unwrap();

        let lib = seed_library(&_db.handle, "Movies", LibraryType::Movie, "").await;
        let t = now_secs();
        let mut item_ids = Vec::new();
        for path in ["/m/a.mkv", "/m/b.mkv"] {
            let item = mariner_core::models::media_item::insert(
                &_db.handle,
                &NewMediaItem::builder()
                    .library_id(lib.id.clone())
                    .path(path.to_string())
                    .size(1)
                    .mtime(t)
                    .season_id(None)
                    .episode_number(None)
                    .album_id(None)
                    .track_number(None)
                    .created_at(t)
                    .updated_at(t)
                    .build()
                    .expect("item"),
            )
            .await
            .expect("insert item");
            item_ids.push(item.id);
        }
        mariner_core::test_support::seed_playback_state(
            &_db.handle,
            &_db.pool,
            &standard.id,
            &item_ids[0],
            1000.0,
            3600.0,
        )
        .await;
        mariner_core::models::playback_state::upsert(
            &_db.pool,
            &_db.handle,
            &mariner_core::UpsertPlaybackState {
                user_id: standard.id.clone(),
                media_item_id: item_ids[0].clone(),
                position_seconds: 3600.0,
                duration_seconds: 3600.0,
                completion: mariner_core::CompletionUpdate::Set(true),
                updated_at: t,
            },
        )
        .await
        .expect("complete first");
        mariner_core::test_support::seed_playback_state(
            &_db.handle,
            &_db.pool,
            &standard.id,
            &item_ids[1],
            500.0,
            3600.0,
        )
        .await;

        let app = router().with_state(state);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/users/{}/stats", standard.id))
                    .header("cookie", format!("mariner_session={standard_token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);

        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/users/{}/stats", standard.id))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body: serde_json::Value =
            serde_json::from_slice(&res.into_body().collect().await.unwrap().to_bytes()).unwrap();
        assert_eq!(body["total_watched_seconds"], 3600);
        assert_eq!(body["total_completed_items"], 1);
        assert_eq!(body["in_progress_items"], 1);
        assert_eq!(body["total_started_items"], 2);
        assert_eq!(body["monthly"].as_array().unwrap().len(), 6);
        assert_eq!(body["library_breakdown"][0]["library_name"], "Movies");
        assert_eq!(body["library_breakdown"][0]["completed_items"], 1);
        assert!(
            body["top_titles"].as_array().unwrap().is_empty(),
            "no metadata rows are seeded, so there are no top titles"
        );
    }
}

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
        let user = mariner_core::test_support::seed_user(&db.handle, "admin", true).await;
        let session = mariner_core::test_support::seed_session(&db.handle, &user.id).await;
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
        let std_user = mariner_core::test_support::seed_user(&db.handle, "bob", false).await;
        let bob_session = mariner_core::test_support::seed_session(&db.handle, &std_user.id).await;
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
        let (state, token, db) = test_state_with_admin().await;
        let inactive = mariner_core::test_support::seed_user(&db.handle, "inactive", false).await;
        let active = mariner_core::test_support::seed_user(&db.handle, "active", false).await;
        let session = mariner_core::test_support::seed_session(&db.handle, &active.id).await;
        // More active accounts than fit on the default sessions page. The
        // directory must have activity for all of them regardless of ID ties.
        for index in 0..mariner_core::PageWindow::DEFAULT_LIMIT {
            let account =
                mariner_core::test_support::seed_user(&db.handle, &format!("other-{index}"), false)
                    .await;
            mariner_core::test_support::seed_session(&db.handle, &account.id).await;
        }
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
        let rows = json.as_array().unwrap();
        let row = |id: &str| rows.iter().find(|row| row["id"] == id).unwrap();
        assert_eq!(
            row(active.id.as_str())["last_seen_at"],
            session.session.last_seen_at
        );
        assert!(row(inactive.id.as_str()).get("last_seen_at").is_none());
        assert_eq!(
            rows.iter()
                .filter(|row| row["last_seen_at"].is_number())
                .count(),
            mariner_core::PageWindow::DEFAULT_LIMIT as usize + 2,
        );
    }

    #[tokio::test]
    async fn standard_user_cannot_list_users() {
        let db = mariner_core::test_support::test_db().await;
        let std_user = mariner_core::test_support::seed_user(&db.handle, "bob", false).await;
        let bob_session = mariner_core::test_support::seed_session(&db.handle, &std_user.id).await;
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

    #[tokio::test]
    async fn admin_cannot_delete_own_account() {
        let (state, token, db) = test_state_with_admin().await;
        let app = test_app(state);

        let session = mariner_core::models::session::find_by_token(&db.pool, &token)
            .await
            .expect("find session")
            .expect("session exists");
        let own_id = session.user_id.to_string();

        let res = app
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri(format!("/api/v1/users/{own_id}"))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(
            res.status(),
            axum::http::StatusCode::CONFLICT,
            "self-deletion must be refused server-side"
        );
    }

    #[tokio::test]
    async fn last_admin_cannot_demote_self_via_route() {
        let (state, token, db) = test_state_with_admin().await;
        let app = test_app(state);

        let session = mariner_core::models::session::find_by_token(&db.pool, &token)
            .await
            .expect("find session")
            .expect("session exists");
        let own_id = session.user_id.to_string();

        let res = app
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/v1/users/{own_id}"))
                    .header("cookie", format!("mariner_session={token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({"is_admin": false, "display_name": null, "max_content_rating": null, "pin": null})
                            .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(
            res.status(),
            axum::http::StatusCode::CONFLICT,
            "demoting the last admin must be refused"
        );
    }

    #[tokio::test]
    async fn admin_ceiling_round_trips_through_the_profile() {
        let (state, token, db) = test_state_with_admin().await;
        let target = mariner_core::test_support::seed_user(&db.handle, "viewer", false).await;
        let target_id = target.id.to_string();
        let app = test_app(state);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/v1/users/{target_id}"))
                    .header("cookie", format!("mariner_session={token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({
                            "is_admin": false,
                            "display_name": "Viewer",
                            "max_content_rating": "PG-13",
                            "pin": null
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), axum::http::StatusCode::OK);
        let body = res.into_body().collect().await.unwrap().to_bytes();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(json["profile"]["max_content_rating"], "PG-13");

        // The ceiling lives on the profile, not the account.
        let profile = mariner_core::models::profile::find_by_user_id(&db.pool, target.id)
            .await
            .expect("profile");
        assert_eq!(profile.max_content_rating.as_deref(), Some("PG-13"));

        let res = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/users/{target_id}"))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), axum::http::StatusCode::OK);
        let body = res.into_body().collect().await.unwrap().to_bytes();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(json["profile"]["max_content_rating"], "PG-13");
    }

    #[tokio::test]
    async fn admin_persona_round_trips_through_the_profile() {
        let (state, token, db) = test_state_with_admin().await;
        let target = mariner_core::test_support::seed_user(&db.handle, "kid", false).await;
        let target_id = target.id.to_string();
        let app = test_app(state);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/v1/users/{target_id}"))
                    .header("cookie", format!("mariner_session={token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({
                            "is_admin": false,
                            "display_name": "Kiddo",
                            "max_content_rating": null,
                            "pin": null,
                            "kind": "kid",
                            "avatar_key": "12-1"
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), axum::http::StatusCode::OK);
        let body = res.into_body().collect().await.unwrap().to_bytes();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(json["profile"]["kind"], "kid");
        assert_eq!(json["profile"]["avatar_key"], "12-1");

        let res = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/users/{target_id}"))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), axum::http::StatusCode::OK);
        let body = res.into_body().collect().await.unwrap().to_bytes();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(json["profile"]["kind"], "kid");
        assert_eq!(json["profile"]["avatar_key"], "12-1");
    }

    #[tokio::test]
    async fn admin_rejects_unknown_persona_kind() {
        let (state, token, db) = test_state_with_admin().await;
        let target = mariner_core::test_support::seed_user(&db.handle, "kid", false).await;
        let target_id = target.id.to_string();
        let app = test_app(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/v1/users/{target_id}"))
                    .header("cookie", format!("mariner_session={token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({
                            "is_admin": false,
                            "display_name": null,
                            "max_content_rating": null,
                            "pin": null,
                            "kind": "wizard"
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), axum::http::StatusCode::UNPROCESSABLE_ENTITY);
    }

    #[tokio::test]
    async fn admin_create_with_unknown_persona_persists_nothing() {
        let (state, token, _db) = test_state_with_admin().await;
        let app = test_app(state.clone());

        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/users")
                    .header("cookie", format!("mariner_session={token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({
                            "username": "ghost",
                            "password": "ghostpass1",
                            "is_admin": false,
                            "kind": "wizard"
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), axum::http::StatusCode::UNPROCESSABLE_ENTITY);
        // The kind was rejected before any write — no half-created account.
        assert!(state.user_service.find_by_username("ghost").await.is_err());
    }

    #[tokio::test]
    async fn admin_update_preserves_avatar_when_omitted() {
        let (state, token, db) = test_state_with_admin().await;
        let target = mariner_core::test_support::seed_user(&db.handle, "kid", false).await;
        let target_id = target.id.to_string();
        let app = test_app(state);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/v1/users/{target_id}"))
                    .header("cookie", format!("mariner_session={token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({
                            "is_admin": false,
                            "display_name": "Kiddo",
                            "max_content_rating": null,
                            "pin": null,
                            "kind": "kid",
                            "avatar_key": "12"
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), axum::http::StatusCode::OK);

        // A later edit that omits kind/avatar must not wipe them.
        let res = app
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/v1/users/{target_id}"))
                    .header("cookie", format!("mariner_session={token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({
                            "is_admin": false,
                            "display_name": "Kiddo",
                            "max_content_rating": "PG",
                            "pin": null
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), axum::http::StatusCode::OK);

        let profile = mariner_core::models::profile::find_by_user_id(&db.pool, target.id)
            .await
            .expect("profile");
        assert_eq!(profile.kind, mariner_core::ProfileKind::Kid);
        assert_eq!(profile.avatar_key.as_deref(), Some("12"));
        assert_eq!(profile.max_content_rating.as_deref(), Some("PG"));
    }
}
