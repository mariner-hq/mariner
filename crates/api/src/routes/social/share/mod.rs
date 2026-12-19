//! Guest sharing routes: this module owns the admin share-token CRUD and the router, while
//! `guest` owns the unauthenticated, token-scoped surface (browse/search, streams, HLS,
//! subtitles, artwork). `pub(crate) use guest::*` keeps handlers at `routes::share::<handler>`.

use crate::error::ApiError;
use crate::middleware::{AuthUser, require_admin};
use crate::routes::dto::ShareTokenResponse;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use mariner_core::ModelError;
use mariner_core::{ItemId, LibraryId};
use serde::Deserialize;
use utoipa::ToSchema;

pub mod guest;
pub(crate) use guest::*;

/// Routes for share token management and guest access.
pub fn router() -> Router<crate::AppState> {
    Router::new()
        .route(
            "/api/v1/share-tokens",
            get(list_share_tokens).post(create_share_token),
        )
        .route(
            "/api/v1/share-tokens/:id",
            axum::routing::delete(revoke_share_token),
        )
        .route(
            "/api/v1/share-tokens/:id/purge",
            axum::routing::delete(purge_share_token),
        )
        // Guest access (no session required — the token IS the credential).
        .route("/api/v1/share/:token", get(get_share_scope))
        .route("/api/v1/share/:token/items", get(get_share_library_items))
        .route("/api/v1/share/:token/items/:id", get(get_share_item))
        .route("/api/v1/share/:token/shows/:id", get(get_guest_show))
        .route(
            "/api/v1/share/:token/seasons/:id/items",
            get(get_guest_season_items),
        )
        // The local image cache is session-gated, so guests get their own token-scoped proxy.
        .route(
            "/api/v1/share/:token/items/:id/images/:kind",
            get(get_guest_item_image),
        )
        .route(
            "/api/v1/share/:token/shows/:id/images/:kind",
            get(get_guest_show_image),
        )
        .route(
            "/api/v1/share/:token/seasons/:id/images/:kind",
            get(get_guest_season_image),
        )
        .route(
            "/api/v1/share/:token/items/:id/technical-info",
            get(get_guest_technical_info),
        )
        .route(
            "/api/v1/share/:token/items/:id/subtitles",
            get(get_guest_subtitles),
        )
        .route(
            "/api/v1/share/:token/items/:id/subtitles/:track_id",
            get(get_guest_subtitle_track),
        )
        .route(
            "/api/v1/share/:token/items/:id/stream",
            get(guest_stream).head(guest_stream),
        )
        // Guest HLS (token-bound, no playback state).
        .route("/api/v1/share/:token/items/:id/hls", get(guest_hls_session))
        .route(
            "/api/v1/share/:token/hls/:session_id",
            axum::routing::delete(guest_end_hls_session),
        )
        .route(
            "/api/v1/share/:token/hls/:session_id/*path",
            get(guest_serve_hls_file).head(guest_serve_hls_file),
        )
}

/// Body for `POST /api/v1/share-tokens`.
#[derive(Debug, Deserialize, ToSchema)]
pub struct CreateShareTokenRequest {
    /// `"library"`, `"item"`, or `"server"` — what the token grants access to.
    pub scope_type: String,
    /// The library or item id, matching `scope_type`; omitted for server tokens.
    #[serde(default)]
    pub scope_id: Option<String>,
    /// Optional token lifetime in seconds from creation; null = never expires.
    /// Must be at least 60 seconds when present.
    #[serde(default)]
    pub expires_in_seconds: Option<i64>,
}

/// A library/item token requires a non-empty `scope_id`; a missing one is a 422.
fn require_scope_id<'a>(
    scope_id: &'a Option<String>,
    scope_type: &str,
) -> Result<&'a str, ApiError> {
    scope_id
        .as_deref()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            ApiError::Model(ModelError::InvalidFieldValue {
                field_name: "scope_id".into(),
                message: format!("scope_id is required for '{scope_type}' tokens"),
            })
        })
}

/// List the calling admin's share tokens, newest first — including revoked
/// and expired ones so outstanding share links stay visible. Admin only.
#[utoipa::path(
    get,
    path = "/api/v1/share-tokens",
    responses(
        (status = 200, description = "The admin's share tokens", body = Vec<ShareTokenResponse>),
        (status = 401, description = "Authentication required"),
        (status = 403, description = "Admin only"),
        (status = 500, description = "Internal server error"),
    ),
    tag = "share-tokens"
)]
async fn list_share_tokens(
    State(state): State<crate::AppState>,
    auth: AuthUser,
) -> Result<Json<Vec<ShareTokenResponse>>, ApiError> {
    require_admin(&auth)?;

    let tokens = state.share_service.list_by_creator(auth.id()).await?;
    Ok(Json(
        tokens.iter().map(ShareTokenResponse::from_token).collect(),
    ))
}

/// Issue a signed, time-limited share token scoped to one library, one item,
/// or the whole server. Admin only.
///
/// The returned token value is the share link secret — embed it in a link
/// like `{base_url}/share/{token}` and send it to the guest.
#[utoipa::path(
    post,
    path = "/api/v1/share-tokens",
    request_body = CreateShareTokenRequest,
    responses(
        (status = 201, description = "Share token created", body = ShareTokenResponse),
        (status = 401, description = "Authentication required"),
        (status = 403, description = "Admin only"),
        (status = 404, description = "Library or item not found (library/item scopes only)"),
        (status = 422, description = "Invalid scope_type or expiry"),
        (status = 500, description = "Internal server error"),
    ),
    tag = "share-tokens"
)]
async fn create_share_token(
    State(state): State<crate::AppState>,
    auth: AuthUser,
    Json(req): Json<CreateShareTokenRequest>,
) -> Result<(StatusCode, Json<ShareTokenResponse>), ApiError> {
    require_admin(&auth)?;

    let created = match req.scope_type.as_str() {
        "library" => {
            let scope_id = require_scope_id(&req.scope_id, "library")?;
            state
                .share_service
                .create_library_token(
                    auth.id(),
                    LibraryId::parse_str(scope_id)?,
                    req.expires_in_seconds,
                )
                .await?
        }
        "item" => {
            let scope_id = require_scope_id(&req.scope_id, "item")?;
            state
                .share_service
                .create_item_token(
                    auth.id(),
                    ItemId::parse_str(scope_id)?,
                    req.expires_in_seconds,
                )
                .await?
        }
        "server" => {
            state
                .share_service
                .create_server_token(auth.id(), req.expires_in_seconds)
                .await?
        }
        other => {
            return Err(ApiError::Model(ModelError::InvalidFieldValue {
                field_name: "scope_type".into(),
                message: format!(
                    "unknown scope type: {other} (expected 'library', 'item' or 'server')"
                ),
            }));
        }
    };

    tracing::info!(
        created_by = %auth.id(),
        scope = %created.scope.as_str(),
        "share token created"
    );

    Ok((
        StatusCode::CREATED,
        Json(ShareTokenResponse::from_created(
            &created.share,
            &created.token,
        )),
    ))
}

/// Revoke a share token immediately — independent of its natural expiry
/// (the "oops, shared the wrong thing" case). Admin only.
/// Idempotent for already-revoked tokens; 401 when the token never existed.
#[utoipa::path(
    delete,
    path = "/api/v1/share-tokens/{id}",
    params(
        ("id" = String, Path, description = "The opaque share token id to revoke"),
    ),
    responses(
        (status = 200, description = "Share token revoked"),
        (status = 401, description = "Authentication required, or share token not found"),
        (status = 403, description = "Admin only"),
        (status = 500, description = "Internal server error"),
    ),
    tag = "share-tokens"
)]
async fn revoke_share_token(
    State(state): State<crate::AppState>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    require_admin(&auth)?;

    let id = mariner_core::ShareTokenId::parse_str(&id)?;
    state.share_service.revoke(&id).await?;

    tracing::info!(
        revoked_by = %auth.id(),
        "share token revoked"
    );

    Ok(Json(serde_json::json!({"status": "revoked"})))
}

/// Hard-delete a share token — removes the row entirely, so the admin's
/// oversight view forgets the link ever existed. Admin only.
///
/// Revocation (the plain `DELETE /share-tokens/{id}`) keeps the row with
/// `revoked_at` set; purge is for when the link should be forgotten, not just
/// killed. 401 when the token never existed.
#[utoipa::path(
    delete,
    path = "/api/v1/share-tokens/{id}/purge",
    params(
        ("id" = String, Path, description = "The opaque share token id to delete"),
    ),
    responses(
        (status = 200, description = "Share token deleted"),
        (status = 401, description = "Authentication required, or share token not found"),
        (status = 403, description = "Admin only"),
        (status = 500, description = "Internal server error"),
    ),
    tag = "share-tokens"
)]
async fn purge_share_token(
    State(state): State<crate::AppState>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    require_admin(&auth)?;

    let id = mariner_core::ShareTokenId::parse_str(&id)?;
    state.share_service.delete_token(&id).await?;

    tracing::info!(
        deleted_by = %auth.id(),
        "share token deleted"
    );

    Ok(Json(serde_json::json!({"status": "deleted"})))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_helpers::body_json;
    use axum::body::Body;
    use axum::http::{Request, header};
    use mariner_core::LibraryType;
    use mariner_core::ShareScope;
    use mariner_core::{self, NewShareToken};
    use serde_json::json;
    use tower::util::ServiceExt;

    /// Seed an admin session, two libraries, and an item in each.
    /// Returns (state, admin_token, lib_a_id, item_a_id, item_b_id, db).
    async fn seed() -> (
        crate::AppState,
        String,
        LibraryId,
        ItemId,
        ItemId,
        mariner_core::test_support::TestDb,
    ) {
        let db = mariner_core::test_support::test_db().await;
        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);

        let admin = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .expect("register admin");
        let admin_token = state
            .auth_service
            .create_session(admin.id)
            .await
            .expect("admin session");

        let t = mariner_core::test_support::now_secs();
        let lib_a = mariner_core::test_support::seed_library(
            &db.handle,
            "Shared A",
            LibraryType::Movie,
            "",
        )
        .await;

        async fn insert_item(
            handle: &mariner_core::write_actor::WriteActorHandle,
            path: &str,
            lib: LibraryId,
            t: i64,
        ) -> ItemId {
            let item = mariner_core::test_support::seed_media_item_with(
                handle,
                &lib,
                path,
                mariner_core::test_support::SeedMediaItemOptions {
                    size: 1024,
                    mtime: t,
                    created_at: t,
                    updated_at: t,
                    ..Default::default()
                },
            )
            .await;
            mariner_core::test_support::insert_media_metadata(
                handle,
                &mariner_core::NewMediaMetadata::builder()
                    .media_item_id(item.id.clone())
                    .title(path.to_owned())
                    .created_at(t)
                    .updated_at(t)
                    .build()
                    .expect("valid metadata"),
            )
            .await
            .expect("insert metadata");
            item.id
        }
        let item_a = insert_item(&db.handle, "/media/a.mp4", lib_a.id.clone(), t).await;

        let lib_b =
            mariner_core::test_support::seed_library(&db.handle, "Other B", LibraryType::Movie, "")
                .await;
        let item_b = insert_item(&db.handle, "/media/b.mp4", lib_b.id, t).await;

        (state, admin_token, lib_a.id, item_a, item_b, db)
    }

    fn test_app(state: crate::AppState) -> axum::Router {
        crate::create_router(state, Vec::new())
    }

    /// The admin seeded by [`seed`] is always the first user.
    async fn admin_id(state: &crate::AppState) -> mariner_core::UserId {
        state.user_service.list_users().await.expect("list users")[0]
            .id
            .clone()
    }

    /// Create a library token via the API and return `(id, raw_token)`.
    async fn create_library_token_via_api_full(
        state: &crate::AppState,
        admin_token: &str,
        library_id: LibraryId,
    ) -> (String, String) {
        let app = test_app(state.clone());
        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/share-tokens")
                    .header("cookie", format!("mariner_session={admin_token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({"scope_type": "library", "scope_id": library_id.to_string()})
                            .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::CREATED);
        let body = body_json(res).await;
        (
            body["id"].as_str().unwrap().to_owned(),
            body["token"].as_str().unwrap().to_owned(),
        )
    }

    /// Create a library token via the API and return its raw value.
    async fn create_library_token_via_api(
        state: &crate::AppState,
        admin_token: &str,
        library_id: LibraryId,
    ) -> String {
        create_library_token_via_api_full(state, admin_token, library_id)
            .await
            .1
    }

    #[tokio::test]
    async fn admin_creates_library_share_token() {
        let (state, admin_token, lib_a, _, _, _db) = seed().await;
        let app = test_app(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/share-tokens")
                    .header("cookie", format!("mariner_session={admin_token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({"scope_type": "library", "scope_id": lib_a.to_string()}).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::CREATED);
        let body = body_json(res).await;
        assert_eq!(body["scope_type"], "library");
        assert_eq!(body["library_id"], lib_a.to_string());
        assert!(body["expires_at"].is_null(), "no expiry by default");
        assert!(body["revoked_at"].is_null());
        let token = body["token"].as_str().expect("token returned");
        assert!(!token.is_empty());
    }

    #[tokio::test]
    async fn admin_creates_item_share_token() {
        let (state, admin_token, _, item_a, _, _db) = seed().await;
        let app = test_app(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/share-tokens")
                    .header("cookie", format!("mariner_session={admin_token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({"scope_type": "item", "scope_id": item_a.to_string()}).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::CREATED);
        let body = body_json(res).await;
        assert_eq!(body["scope_type"], "item");
        assert_eq!(body["item_id"], item_a.to_string());
        assert!(body["library_id"].is_null());
    }

    #[tokio::test]
    async fn standard_user_cannot_create_share_tokens() {
        let (state, _admin_token, lib_a, _, _, _db) = seed().await;
        let std_user = state
            .user_service
            .create_user("bob", "bobpass1", None, false)
            .await
            .expect("create bob");
        let bob_token = state
            .auth_service
            .create_session(std_user.id)
            .await
            .expect("bob session");
        let app = test_app(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/share-tokens")
                    .header("cookie", format!("mariner_session={bob_token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({"scope_type": "library", "scope_id": lib_a.to_string()}).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn admin_share_token_endpoints_require_auth() {
        let (state, _, _, _, _, _db) = seed().await;
        let app = test_app(state);

        for (method, uri) in [
            ("GET", "/api/v1/share-tokens"),
            ("POST", "/api/v1/share-tokens"),
            ("DELETE", "/api/v1/share-tokens/some-token"),
        ] {
            let res = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method(method)
                        .uri(uri)
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(
                res.status(),
                StatusCode::UNAUTHORIZED,
                "{method} {uri} must require auth"
            );
        }
    }

    #[tokio::test]
    async fn create_token_with_unknown_scope_type_is_422() {
        let (state, admin_token, _, _, _, _db) = seed().await;
        let app = test_app(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/share-tokens")
                    .header("cookie", format!("mariner_session={admin_token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({"scope_type": "collection", "scope_id": "1"}).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    }

    #[tokio::test]
    async fn create_token_for_missing_library_is_404() {
        let (state, admin_token, _, _, _, _db) = seed().await;
        let app = test_app(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/share-tokens")
                    .header("cookie", format!("mariner_session={admin_token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({"scope_type": "library", "scope_id": "00000000-0000-4000-8000-000000000000"}).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn admin_lists_own_tokens() {
        let (state, admin_token, lib_a, _, _, _db) = seed().await;
        let (id, token) = create_library_token_via_api_full(&state, &admin_token, lib_a).await;
        let app = test_app(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/share-tokens")
                    .header("cookie", format!("mariner_session={admin_token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        let list = body.as_array().expect("array");
        let listed = list
            .iter()
            .find(|t| t["id"] == id)
            .expect("issued token must appear in the admin's list");
        assert!(
            listed.get("token").is_none(),
            "list responses must not serialize the raw token"
        );
        assert!(!token.is_empty());
    }

    #[tokio::test]
    async fn admin_revokes_token_then_guest_is_rejected() {
        let (state, admin_token, lib_a, _, _, _db) = seed().await;
        let (id, token) = create_library_token_via_api_full(&state, &admin_token, lib_a).await;

        let app = test_app(state.clone());
        let res = app
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri(format!("/api/v1/share-tokens/{id}"))
                    .header("cookie", format!("mariner_session={admin_token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);

        let app = test_app(state);
        let res = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/share/{token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn revoking_nonexistent_token_is_unauthorized() {
        let (state, admin_token, _, _, _, _db) = seed().await;
        let app = test_app(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri("/api/v1/share-tokens/00000000-0000-4000-8000-000000000000")
                    .header("cookie", format!("mariner_session={admin_token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        // Unknown, expired and revoked tokens are all invalid credentials → 401.
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn malformed_share_token_id_is_422() {
        let (state, admin_token, _, _, _, _db) = seed().await;
        let app = test_app(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri("/api/v1/share-tokens/not-a-uuid")
                    .header("cookie", format!("mariner_session={admin_token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    }

    #[tokio::test]
    async fn guest_library_token_resolves_to_library() {
        let (state, admin_token, lib_a, _, _, _db) = seed().await;
        let token = create_library_token_via_api(&state, &admin_token, lib_a.clone()).await;
        let app = test_app(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/share/{token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["scope_type"], "library");
        assert_eq!(body["library"]["id"], lib_a.to_string());
        assert!(body["item"].is_null());
    }

    #[tokio::test]
    async fn guest_item_token_resolves_to_item() {
        let (state, _admin_token, _, item_a, _, _db) = seed().await;
        let token = state
            .share_service
            .create_item_token(admin_id(&state).await, item_a.clone(), None)
            .await
            .expect("create item token")
            .token;
        let app = test_app(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/share/{token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["scope_type"], "item");
        assert_eq!(body["item"]["id"], item_a.to_string());
        assert!(body["library"].is_null());
    }

    #[tokio::test]
    async fn guest_library_token_lists_only_that_library() {
        let (state, admin_token, lib_a, item_a, item_b, _db) = seed().await;
        let token = create_library_token_via_api(&state, &admin_token, lib_a).await;
        let app = test_app(state);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/share/{token}/items"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        let items = body["items"].as_array().expect("items array");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["item"]["id"], item_a.to_string());

        // An item from the other library is outside the scope → 403.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/share/{token}/items/{item_b}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(
            res.status(),
            StatusCode::FORBIDDEN,
            "library token must not grant items from another library"
        );

        let res = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/share/{token}/items/{item_a}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn item_scoped_token_cannot_browse_the_containing_library() {
        let (state, _admin_token, _, item_a, _, _db) = seed().await;
        let token = state
            .share_service
            .create_item_token(admin_id(&state).await, item_a.clone(), None)
            .await
            .expect("create item token")
            .token;
        let app = test_app(state);

        // An item token cannot browse the containing library → 403.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/share/{token}/items"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);

        let res = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/share/{token}/items/{item_a}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn library_token_for_missing_item_returns_404() {
        let (state, admin_token, lib_a, _, _, _db) = seed().await;
        let token = create_library_token_via_api(&state, &admin_token, lib_a).await;
        let app = test_app(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!(
                        "/api/v1/share/{token}/items/00000000-0000-4000-8000-000000000000"
                    ))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        // The scope lookup reports a missing item as 404 (MediaItemNotFound), never 403:
        // the guest must not learn whether the id is out of scope or simply gone.
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn expired_token_is_rejected() {
        let (state, _, lib_a, _, _, db) = seed().await;
        let admin = admin_id(&state).await;

        let now = mariner_core::test_support::now_secs();
        let expired_token = "expired-test-token".to_owned();
        mariner_core::models::share_token::insert(
            &db.handle,
            &NewShareToken {
                id: mariner_core::ShareTokenId::new(),
                token: expired_token.clone(),
                scope: ShareScope::Library,
                library_id: Some(lib_a),
                item_id: None,
                created_by: admin,
                created_at: now - 1000,
                expires_at: Some(now - 1),
            },
        )
        .await
        .expect("insert expired token");

        let app = test_app(state);
        let res = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/share/{expired_token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn unknown_token_is_rejected() {
        let (state, _, _, _, _, _db) = seed().await;
        let app = test_app(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/share/not-a-real-token")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn guest_stream_serves_scoped_item_and_blocks_out_of_scope() {
        let (state, admin_token, lib_a, item_a, item_b, _db) = seed().await;
        let token = create_library_token_via_api(&state, &admin_token, lib_a).await;

        let dir = tempfile::tempdir().expect("tempdir");
        let file_path = dir.path().join("a.mp4");
        std::fs::write(&file_path, vec![0u8; 1024]).expect("write file");
        _db.handle
            .update(
                mariner_core::write_actor::WritePriority::Low,
                mariner_core::write_actor::TableName::MediaItems,
                vec!["path"],
                vec![mariner_core::write_actor::SqlValue::text(
                    file_path.to_string_lossy().to_string(),
                )],
                vec!["id"],
                vec![mariner_core::write_actor::SqlValue::text(
                    item_a.to_string(),
                )],
            )
            .await
            .expect("update item path");

        let app = test_app(state);

        // Scoped item streams (200 with Content-Length — direct play).
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/share/{token}/items/{}/stream", item_a))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert!(res.headers().get(header::CONTENT_LENGTH).is_some());

        let res = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/share/{token}/items/{}/stream", item_b))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn guest_hls_end_requires_a_valid_token() {
        let (state, _, _, _, _, _db) = seed().await;
        let app = test_app(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri("/api/v1/share/not-a-real-token/hls/some-session")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn guest_hls_serve_requires_a_valid_token() {
        let (state, _, _, _, _, _db) = seed().await;
        let app = test_app(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/share/not-a-real-token/hls/some-session/master.m3u8")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn guest_hls_end_rejects_a_foreign_session() {
        let (state, admin_token, lib_a, _, _, _db) = seed().await;
        let token = create_library_token_via_api(&state, &admin_token, lib_a).await;
        let app = test_app(state);

        // A token that does not own the session → 404, never confirming the session exists.
        let res = app
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri(format!(
                        "/api/v1/share/{token}/hls/00000000-0000-4000-8000-000000000000"
                    ))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
    }

    /// Create a server-scoped token via the API and return its value.
    async fn create_server_token_via_api(state: &crate::AppState, admin_token: &str) -> String {
        let app = test_app(state.clone());
        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/share-tokens")
                    .header("cookie", format!("mariner_session={admin_token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(json!({"scope_type": "server"}).to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::CREATED);
        body_json(res).await["token"].as_str().unwrap().to_owned()
    }

    #[tokio::test]
    async fn admin_creates_server_token_without_a_scope_id() {
        let (state, admin_token, _, _, _, _db) = seed().await;
        let app = test_app(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/share-tokens")
                    .header("cookie", format!("mariner_session={admin_token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(json!({"scope_type": "server"}).to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::CREATED);
        let body = body_json(res).await;
        assert_eq!(body["scope_type"], "server");
        assert!(body["library_id"].is_null());
        assert!(body["item_id"].is_null());
    }

    #[tokio::test]
    async fn library_token_without_a_scope_id_is_422() {
        let (state, admin_token, _, _, _, _db) = seed().await;
        let app = test_app(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/share-tokens")
                    .header("cookie", format!("mariner_session={admin_token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(json!({"scope_type": "library"}).to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    }

    #[tokio::test]
    async fn server_token_resolves_to_all_libraries() {
        let (state, admin_token, lib_a, _, _, _db) = seed().await;
        let token = create_server_token_via_api(&state, &admin_token).await;
        let app = test_app(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/share/{token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["scope_type"], "server");
        assert!(body["library"].is_null());
        assert!(body["item"].is_null());
        let libraries = body["libraries"].as_array().expect("libraries array");
        assert!(
            libraries.iter().any(|l| l["id"] == lib_a.to_string()),
            "the shared server must list the seeded library"
        );
    }

    #[tokio::test]
    async fn server_token_browses_a_chosen_library() {
        let (state, admin_token, lib_a, item_a, _, _db) = seed().await;
        let token = create_server_token_via_api(&state, &admin_token).await;
        let app = test_app(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/share/{token}/items?library_id={lib_a}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        let items = body["items"].as_array().expect("items array");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["item"]["id"], item_a.to_string());
    }

    #[tokio::test]
    async fn server_token_items_require_a_library_id() {
        let (state, admin_token, _, _, _, _db) = seed().await;
        let token = create_server_token_via_api(&state, &admin_token).await;
        let app = test_app(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/share/{token}/items"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    }

    #[tokio::test]
    async fn guest_library_token_browses_show_and_season() {
        use mariner_core::{NewTvSeason, NewTvShow};

        let db = mariner_core::test_support::test_db().await;
        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
        let admin = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .expect("register admin");
        let admin_token = state
            .auth_service
            .create_session(admin.id)
            .await
            .expect("admin session");

        let t = mariner_core::test_support::now_secs();
        let lib =
            mariner_core::test_support::seed_library(&db.handle, "TV", LibraryType::Tv, "").await;
        let show = mariner_core::test_support::insert_tv_show(
            &db.handle,
            &NewTvShow {
                library_id: lib.id.clone(),
                title: "The Show".to_owned(),
                provider_id: None,
                provider: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("seed show");
        let season = mariner_core::test_support::insert_tv_season(
            &db.handle,
            &NewTvSeason {
                show_id: show.id.clone(),
                season_number: 1,
                provider_id: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("seed season");
        let episode = mariner_core::models::media_item::insert(
            &db.handle,
            &mariner_core::NewMediaItem::builder()
                .library_id(lib.id.clone())
                .path("/tv/the-show/s01e01.mkv".to_owned())
                .size(1_000)
                .mtime(t)
                .season_id(Some(season.id.clone()))
                .episode_number(Some(1))
                .album_id(None)
                .track_number(None)
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("valid NewMediaItem"),
        )
        .await
        .expect("seed episode");

        let token = create_library_token_via_api(&state, &admin_token, lib.id.clone()).await;
        let app = test_app(state.clone());

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/share/{token}/shows/{}", show.id))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["show"]["title"], "The Show");
        assert_eq!(body["seasons"].as_array().unwrap().len(), 1);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/share/{token}/seasons/{}/items", season.id))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["total"], 1);
        assert_eq!(body["items"][0]["id"], episode.id.to_string());

        let item_token = state
            .share_service
            .create_item_token(admin_id(&state).await, episode.id.clone(), None)
            .await
            .expect("item token")
            .token;
        let res = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/share/{item_token}/shows/{}", show.id))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn guest_library_search_filters_results() {
        let (state, admin_token, lib_a, _, _, _db) = seed().await;
        let token = create_library_token_via_api(&state, &admin_token, lib_a).await;
        let app = test_app(state);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/share/{token}/items"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(body_json(res).await["total"], 1);

        let res = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/share/{token}/items?q=zzz-no-such-title"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(body_json(res).await["total"], 0);
    }

    #[tokio::test]
    async fn guest_subtitles_reject_an_out_of_scope_item() {
        let (state, admin_token, lib_a, _, item_b, _db) = seed().await;
        let token = create_library_token_via_api(&state, &admin_token, lib_a).await;
        let app = test_app(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/share/{token}/items/{item_b}/subtitles"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
    }

    async fn insert_translation(
        handle: &mariner_core::write_actor::WriteActorHandle,
        entity_type: &str,
        entity_id: &str,
        language: &str,
        field: &str,
        value: &str,
    ) {
        use mariner_core::write_actor::{SqlValue, TableName, WritePriority};
        let t = mariner_core::test_support::now_secs();
        handle
            .insert(
                WritePriority::Low,
                TableName::MetadataTranslations,
                vec![
                    "entity_type",
                    "entity_id",
                    "language",
                    "field",
                    "value",
                    "normalized_value",
                    "source",
                    "created_at",
                    "updated_at",
                ],
                vec![
                    SqlValue::text(entity_type),
                    SqlValue::text(entity_id),
                    SqlValue::text(language),
                    SqlValue::text(field),
                    SqlValue::text(value),
                    SqlValue::text(mariner_core::normalize_name(value)),
                    SqlValue::text("tmdb"),
                    SqlValue::integer(t),
                    SqlValue::integer(t),
                ],
            )
            .await
            .expect("seed translation");
    }

    #[tokio::test]
    async fn guest_item_responses_follow_accept_language() {
        let (state, admin_token, lib_a, item_a, _, db) = seed().await;
        insert_translation(
            &db.handle,
            "movie",
            &item_a.to_string(),
            "ar",
            "title",
            "فيلم عربي",
        )
        .await;
        let library_token = create_library_token_via_api(&state, &admin_token, lib_a).await;
        let item_token = state
            .share_service
            .create_item_token(admin_id(&state).await, item_a.clone(), None)
            .await
            .expect("create item token")
            .token;
        let app = test_app(state);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/share/{library_token}/items"))
                    .header("accept-language", "ar-SA,ar;q=0.9")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["items"][0]["item"]["title"], "فيلم عربي");

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/share/{library_token}/items/{item_a}"))
                    .header("accept-language", "ar")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(body_json(res).await["title"], "فيلم عربي");

        let res = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/share/{item_token}"))
                    .header("accept-language", "ar")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(body_json(res).await["item"]["title"], "فيلم عربي");
    }

    #[tokio::test]
    async fn guest_show_and_season_items_follow_accept_language() {
        use mariner_core::{NewTvSeason, NewTvShow};

        let db = mariner_core::test_support::test_db().await;
        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
        let admin = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .expect("register admin");
        let admin_token = state
            .auth_service
            .create_session(admin.id)
            .await
            .expect("admin session");

        let t = mariner_core::test_support::now_secs();
        let lib =
            mariner_core::test_support::seed_library(&db.handle, "TV", LibraryType::Tv, "").await;
        let show = mariner_core::test_support::insert_tv_show(
            &db.handle,
            &NewTvShow {
                library_id: lib.id.clone(),
                title: "The Show".to_owned(),
                provider_id: None,
                provider: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("seed show");
        let season = mariner_core::test_support::insert_tv_season(
            &db.handle,
            &NewTvSeason {
                show_id: show.id.clone(),
                season_number: 1,
                provider_id: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("seed season");
        let episode = mariner_core::models::media_item::insert(
            &db.handle,
            &mariner_core::NewMediaItem::builder()
                .library_id(lib.id.clone())
                .path("/tv/the-show/s01e01.mkv".to_owned())
                .size(1_000)
                .mtime(t)
                .season_id(Some(season.id.clone()))
                .episode_number(Some(1))
                .album_id(None)
                .track_number(None)
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("valid NewMediaItem"),
        )
        .await
        .expect("seed episode");
        mariner_core::test_support::insert_media_metadata(
            &db.handle,
            &mariner_core::NewMediaMetadata::builder()
                .media_item_id(episode.id.clone())
                .title("Episode One".to_owned())
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("metadata"),
        )
        .await
        .expect("insert episode metadata");
        insert_translation(
            &db.handle,
            "show",
            &show.id.to_string(),
            "ar",
            "title",
            "العرض",
        )
        .await;
        insert_translation(
            &db.handle,
            "season",
            &season.id.to_string(),
            "ar",
            "name",
            "الموسم الأول",
        )
        .await;
        insert_translation(
            &db.handle,
            "episode",
            &episode.id.to_string(),
            "ar",
            "title",
            "الحلقة الأولى",
        )
        .await;

        let token = create_library_token_via_api(&state, &admin_token, lib.id.clone()).await;
        let app = test_app(state);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/share/{token}/shows/{}", show.id))
                    .header("accept-language", "ar")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["show"]["title"], "العرض");
        assert_eq!(body["seasons"][0]["name"], "الموسم الأول");

        let res = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/share/{token}/seasons/{}/items", season.id))
                    .header("accept-language", "ar")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["items"][0]["title"], "الحلقة الأولى");
    }
}
