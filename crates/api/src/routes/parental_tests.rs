//! Parental-controls acceptance tests — enforcement across browse, search,
//! and smart-playlist surfaces, plus the PIN-gated session override.
//!
//! These run against the full router (auth + users + content routes) exactly
//! as a client would: restricted content must be absent from a restricted
//! user's API responses at the query layer, PIN entry must lift the
//! restriction for the current session only, and the restriction must return
//! on a new session.

#![cfg(test)]

use crate::test_helpers::body_json;
use crate::AppState;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use mariner_core::media_item;
use mariner_core::parental::ContentRestriction;
use mariner_core::services::Viewer;
use mariner_core::test_support::{now_secs, test_db};
use mariner_core::write_actor::WriteActorHandle;
use mariner_core::NewMediaMetadata;
use mariner_core::{ItemId, LibraryId};
use mariner_core::{Library, LibraryType};
use serde_json::{json, Value};
use sqlx::SqlitePool;
use tower::util::ServiceExt;

fn app(state: AppState) -> axum::Router {
    crate::create_router(state, Vec::new())
}

async fn seed_library(handle: &WriteActorHandle) -> Library {
    let t = now_secs();
    mariner_core::test_support::seed_library(
        handle,
        &format!("parental_lib_{t}"),
        LibraryType::Movie,
        "",
    )
    .await
}

/// Seed a movie with the given content rating (None = no rating data).
async fn seed_item(
    handle: &WriteActorHandle,
    _pool: &SqlitePool,
    library_id: LibraryId,
    path: &str,
    rating: Option<&str>,
) -> String {
    let t = now_secs();
    let item = mariner_core::test_support::seed_media_item_with(
        handle,
        &library_id,
        path,
        mariner_core::test_support::SeedMediaItemOptions {
            size: 1024,
            ..Default::default()
        },
    )
    .await;

    mariner_core::test_support::insert_media_metadata(
        handle,
        &NewMediaMetadata::builder()
            .media_item_id(item.id.clone())
            .title(path.to_owned())
            .year(None)
            .runtime(None)
            .overview(None)
            .poster_url(None)
            .provider_id(None)
            .provider(None)
            .release_date(None)
            .vote_average(None)
            .vote_count(None)
            .content_rating(rating.map(str::to_owned))
            .created_at(t)
            .updated_at(t)
            .build()
            .expect("valid NewMediaMetadata"),
    )
    .await
    .expect("seed metadata");

    item.id.to_string()
}

/// Create the fixture: an admin, a restricted kid (max "PG-13", PIN "1234"),
/// and a library with three items — a G-rated movie, an R-rated movie
/// (restricted, backed by a real temp file so streaming works once allowed),
/// and an unrated movie (no rating data to enforce).
async fn restricted_fixture() -> (
    AppState,
    String,
    String,
    String,
    LibraryId,
    mariner_core::test_support::TestDb,
) {
    let db = test_db().await;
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

    let kid = state
        .user_service
        .create_user("kid", "kidpass1", None, false)
        .await
        .expect("create kid");

    // Admin configures the restriction + PIN (service-level; the HTTP path
    // is covered by `admin_can_set_restriction_via_users_endpoint`).
    state
        .user_service
        .update_user(kid.id.clone(), None, false, Some("PG-13"), Some("1234"))
        .await
        .expect("set restriction + pin");

    let library = seed_library(&db.handle).await;
    //  the kid needs an explicit grant to the library before any
    // content surface (browse/stream) will serve it.
    state
        .user_service
        .grant_library(kid.id.clone(), library.id.clone())
        .await
        .expect("grant library");

    let kid_token = state
        .auth_service
        .create_session(kid.id)
        .await
        .expect("kid session");
    let _g = seed_item(
        &db.handle,
        &db.pool,
        library.id.clone(),
        "/movies/g_rated.mkv",
        Some("G"),
    )
    .await;
    let restricted = seed_item(
        &db.handle,
        &db.pool,
        library.id.clone(),
        "/movies/r_rated.mkv",
        Some("R"),
    )
    .await;
    let _unrated = seed_item(
        &db.handle,
        &db.pool,
        library.id.clone(),
        "/movies/unrated.mkv",
        None,
    )
    .await;

    (state, admin_token, kid_token, restricted, library.id, db)
}

/// The ids returned by a paginated `/items`-style response.
fn item_ids(body: &Value) -> Vec<String> {
    body["items"]
        .as_array()
        .expect("items array")
        .iter()
        .map(|entry| {
            // Tagged library entries carry the id at `item.id` (movie/music)
            // or `show.id` (tv); flat listing surfaces (e.g. favorites) keep
            // it directly at `id`.
            if entry["kind"] == "tv" {
                entry["show"]["id"].as_str().expect("show id").to_owned()
            } else if entry.get("item").is_some() {
                entry["item"]["id"].as_str().expect("item id").to_owned()
            } else {
                entry["id"].as_str().expect("item id").to_owned()
            }
        })
        .collect()
}

fn request(method: &str, uri: &str, token: &str) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(uri)
        .header("cookie", format!("mariner_session={token}"))
        .body(Body::empty())
        .unwrap()
}

fn request_json(method: &str, uri: &str, token: &str, body: Value) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(uri)
        .header("cookie", format!("mariner_session={token}"))
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap()
}

async fn login(app: &axum::Router, username: &str, password: &str) -> String {
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/auth/login")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"username": username, "password": password}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    body_json(res).await["token"]
        .as_str()
        .expect("session token")
        .to_owned()
}

/// The item ids returned by a library-items browse for `token`.
async fn browse_library(app: &axum::Router, token: &str, library_id: LibraryId) -> Vec<String> {
    let res = app
        .clone()
        .oneshot(request(
            "GET",
            &format!("/api/v1/libraries/{}/items", library_id),
            token,
        ))
        .await
        .unwrap();
    item_ids(&body_json(res).await)
}

#[tokio::test]
async fn restricted_item_absent_from_browse_search_and_playlist_results() {
    let (state, admin_token, kid_token, restricted_id, library_id, _db) =
        restricted_fixture().await;
    let app = app(state);

    let res = app
        .clone()
        .oneshot(request(
            "GET",
            &format!("/api/v1/libraries/{library_id}/items"),
            &kid_token,
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = body_json(res).await;
    let ids = item_ids(&body);
    assert!(
        !ids.contains(&restricted_id),
        "R-rated item must be absent from restricted browse results: {ids:?}"
    );
    assert_eq!(
        body["total"], 2,
        "paginated total must reflect the filter, not the raw row count"
    );

    // The same browse call as the admin still shows the restricted item.
    let res = app
        .clone()
        .oneshot(request(
            "GET",
            &format!("/api/v1/libraries/{library_id}/items"),
            &admin_token,
        ))
        .await
        .unwrap();
    let admin_ids = item_ids(&body_json(res).await);
    assert!(
        admin_ids.contains(&restricted_id),
        "admins are never restricted: {admin_ids:?}"
    );

    let res = app
        .clone()
        .oneshot(request("GET", "/api/v1/search?q=r_rated", &kid_token))
        .await
        .unwrap();
    let search_ids = item_ids(&body_json(res).await);
    assert!(
        !search_ids.contains(&restricted_id),
        "R-rated item must be absent from restricted search results: {search_ids:?}"
    );

    // The search still works for allowed content.
    let res = app
        .clone()
        .oneshot(request("GET", "/api/v1/search?q=g_rated", &kid_token))
        .await
        .unwrap();
    let g_ids = item_ids(&body_json(res).await);
    assert_eq!(
        g_ids.len(),
        1,
        "G-rated movie should be searchable: {g_ids:?}"
    );

    // Empty rules = match-everything playlist, owned by the kid (playlists are
    // private to their owner).
    let res = app
        .clone()
        .oneshot(request_json(
            "POST",
            "/api/v1/smart-playlists",
            &kid_token,
            json!({"name": "Everything", "rules": null, "sorts": []}),
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::CREATED);
    let playlist_id = body_json(res).await["id"]
        .as_str()
        .expect("playlist id")
        .to_owned();

    let res = app
        .clone()
        .oneshot(request(
            "GET",
            &format!("/api/v1/smart-playlists/{playlist_id}/items"),
            &kid_token,
        ))
        .await
        .unwrap();
    let playlist_ids = item_ids(&body_json(res).await);
    assert!(
        !playlist_ids.contains(&restricted_id),
        "R-rated item must be absent from restricted playlist results: {playlist_ids:?}"
    );
}

#[tokio::test]
async fn restricted_item_detail_returns_404_for_restricted_user() {
    let (state, _admin_token, kid_token, restricted_id, _library_id, _db) =
        restricted_fixture().await;
    let app = app(state);

    let res = app
        .oneshot(request(
            "GET",
            &format!("/api/v1/items/{restricted_id}"),
            &kid_token,
        ))
        .await
        .unwrap();
    assert_eq!(
        res.status(),
        StatusCode::NOT_FOUND,
        "restricted users must not even learn the item exists (404, no info leak)"
    );
}

#[tokio::test]
async fn correct_pin_lifts_restriction_for_the_session() {
    let (state, _admin_token, kid_token, restricted_id, library_id, _db) =
        restricted_fixture().await;
    let app = app(state);

    // Before the PIN: restricted.
    let ids = browse_library(&app, &kid_token, library_id.clone()).await;
    assert!(!ids.contains(&restricted_id));

    // Wrong PIN: 401, restriction stays.
    let res = app
        .clone()
        .oneshot(request_json(
            "POST",
            "/api/v1/auth/pin-override",
            &kid_token,
            json!({"pin": "9999"}),
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    let ids = browse_library(&app, &kid_token, library_id.clone()).await;
    assert!(
        !ids.contains(&restricted_id),
        "wrong PIN must not lift the restriction"
    );

    // Correct PIN: 200, restriction lifted for this session.
    let res = app
        .clone()
        .oneshot(request_json(
            "POST",
            "/api/v1/auth/pin-override",
            &kid_token,
            json!({"pin": "1234"}),
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = body_json(res).await;
    assert_eq!(body["status"], "override_active");
    assert!(body["expires_at"].as_i64().is_some());

    let ids = browse_library(&app, &kid_token, library_id).await;
    assert!(
        ids.contains(&restricted_id),
        "correct PIN must lift the restriction for the session: {ids:?}"
    );
}

#[tokio::test]
async fn restriction_returns_on_a_new_session_after_override() {
    let (state, _admin_token, _kid_token, restricted_id, library_id, _db) =
        restricted_fixture().await;
    let app = app(state);

    // Log in as the kid through the real auth endpoint to get a session.
    let token = login(&app, "kid", "kidpass1").await;

    // Lift the restriction on session 1.
    let res = app
        .clone()
        .oneshot(request_json(
            "POST",
            "/api/v1/auth/pin-override",
            &token,
            json!({"pin": "1234"}),
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    // Session 1: restriction lifted.
    let ids = browse_library(&app, &token, library_id.clone()).await;
    assert!(ids.contains(&restricted_id), "override should be active");

    // Session 2 (fresh login): the restriction is back — the override is
    // session-scoped and never outlives its session.
    let token2 = login(&app, "kid", "kidpass1").await;
    let ids = browse_library(&app, &token2, library_id).await;
    assert!(
        !ids.contains(&restricted_id),
        "restriction must return on a new session after PIN-override expiry: {ids:?}"
    );
}

#[tokio::test]
async fn pin_override_rejected_when_account_unrestricted_or_pin_unset() {
    let db = test_db().await;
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
    let kid = state
        .user_service
        .create_user("kid", "kidpass1", None, false)
        .await
        .expect("create kid");
    let kid_token = state
        .auth_service
        .create_session(kid.id.clone())
        .await
        .expect("kid session");

    // Restricted user with no PIN configured: 422, not 401.
    state
        .user_service
        .update_user(kid.id, None, false, Some("PG"), None)
        .await
        .expect("set restriction without pin");

    let app = app(state);

    // Admin: nothing to lift.
    let res = app
        .clone()
        .oneshot(request_json(
            "POST",
            "/api/v1/auth/pin-override",
            &admin_token,
            json!({"pin": "1234"}),
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);

    let res = app
        .clone()
        .oneshot(request_json(
            "POST",
            "/api/v1/auth/pin-override",
            &kid_token,
            json!({"pin": "1234"}),
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn admin_can_set_restriction_via_users_endpoint() {
    let db = test_db().await;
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
    let kid = state
        .user_service
        .create_user("kid", "kidpass1", None, false)
        .await
        .expect("create kid");

    let app = app(state);

    // PUT /users/{id} — set display name, restriction, and PIN in one call.
    let res = app
        .clone()
        .oneshot(request_json(
            "PUT",
            &format!("/api/v1/users/{}", kid.id),
            &admin_token,
            json!({
                "display_name": "Little One",
                "is_admin": false,
                "max_content_rating": "PG",
                "pin": "4321",
            }),
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let user = body_json(res).await;
    assert_eq!(user["profile"]["max_content_rating"], "PG");
    assert_eq!(user["display_name"], "Little One");

    // Unknown ratings and malformed PINs are rejected with 422.
    let res = app
        .clone()
        .oneshot(request_json(
            "PUT",
            &format!("/api/v1/users/{}", kid.id),
            &admin_token,
            json!({
                "display_name": null,
                "is_admin": false,
                "max_content_rating": "FSK 16",
                "pin": null,
            }),
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);

    let res = app
        .clone()
        .oneshot(request_json(
            "PUT",
            &format!("/api/v1/users/{}", kid.id),
            &admin_token,
            json!({
                "display_name": null,
                "is_admin": false,
                "max_content_rating": null,
                "pin": "12ab",
            }),
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);

    // A standard user cannot update accounts (admin-only).
    let kid_token = login(&app, "kid", "kidpass1").await;
    let res = app
        .clone()
        .oneshot(request_json(
            "PUT",
            &format!("/api/v1/users/{}", kid.id),
            &kid_token,
            json!({
                "display_name": null,
                "is_admin": false,
                "max_content_rating": null,
                "pin": null,
            }),
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::FORBIDDEN);
}

/// Fixture for the streaming test: a restricted kid, a real media file on
/// disk, and an R-rated item pointing at it. The tempdir is leaked so the
/// file survives for the whole test process.
async fn streaming_fixture() -> (AppState, String, String, mariner_core::test_support::TestDb) {
    let db = test_db().await;
    let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);

    let admin = state
        .user_service
        .register_first_admin("admin", "password", None)
        .await
        .expect("register admin");
    let _admin_token = state
        .auth_service
        .create_session(admin.id)
        .await
        .expect("admin session");

    let kid = state
        .user_service
        .create_user("kid", "kidpass1", None, false)
        .await
        .expect("create kid");
    state
        .user_service
        .update_user(kid.id.clone(), None, false, Some("PG-13"), Some("1234"))
        .await
        .expect("set restriction + pin");
    let library = seed_library(&db.handle).await;
    //  the kid needs an explicit grant to the library before any
    // content surface (browse/stream) will serve it.
    state
        .user_service
        .grant_library(kid.id.clone(), library.id.clone())
        .await
        .expect("grant library");

    let kid_token = state
        .auth_service
        .create_session(kid.id)
        .await
        .expect("kid session");

    let dir = tempfile::tempdir().expect("tempdir");
    let file_path = dir.path().join("scary.mkv");
    std::fs::write(&file_path, b"fake media bytes").expect("write media file");
    std::mem::forget(dir); // keep the file alive for the process lifetime

    let restricted = seed_item(
        &db.handle,
        &db.pool,
        library.id,
        file_path.to_str().unwrap(),
        Some("R"),
    )
    .await;

    (state, kid_token, restricted, db)
}

#[tokio::test]
async fn restricted_item_cannot_be_streamed_until_pin_override() {
    let (state, kid_token, restricted_id, _db) = streaming_fixture().await;
    let app = app(state);

    // Restricted: the stream endpoint reports the item as not found.
    let res = app
        .clone()
        .oneshot(request(
            "GET",
            &format!("/api/v1/items/{restricted_id}/stream"),
            &kid_token,
        ))
        .await
        .unwrap();
    assert_eq!(
        res.status(),
        StatusCode::NOT_FOUND,
        "restricted items must not be streamable"
    );

    // HLS session start is blocked the same way.
    let res = app
        .clone()
        .oneshot(request(
            "GET",
            &format!("/api/v1/items/{restricted_id}/hls"),
            &kid_token,
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);

    // After the PIN override, the file streams (200 — the file exists).
    let res = app
        .clone()
        .oneshot(request_json(
            "POST",
            "/api/v1/auth/pin-override",
            &kid_token,
            json!({"pin": "1234"}),
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    let res = app
        .clone()
        .oneshot(request(
            "GET",
            &format!("/api/v1/items/{restricted_id}/stream"),
            &kid_token,
        ))
        .await
        .unwrap();
    assert_eq!(
        res.status(),
        StatusCode::OK,
        "after a valid PIN the item must stream"
    );
}

#[tokio::test]
async fn restricted_item_subtitles_and_technical_info_are_blocked() {
    let (state, _admin_token, kid_token, restricted_id, _library_id, _db) =
        restricted_fixture().await;
    let app = app(state);

    let res = app
        .clone()
        .oneshot(request(
            "GET",
            &format!("/api/v1/items/{restricted_id}/subtitles"),
            &kid_token,
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);

    let res = app
        .clone()
        .oneshot(request(
            "GET",
            &format!("/api/v1/items/{restricted_id}/technical-info"),
            &kid_token,
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);

    // The admin still reaches them (404 here only because the item exists —
    // technical-info with no probe data returns 200 with nulls).
    let res = app
        .clone()
        .oneshot(request(
            "GET",
            &format!("/api/v1/items/{restricted_id}/technical-info"),
            &_admin_token,
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
}

#[tokio::test]
async fn restricted_item_playback_state_is_blocked() {
    let (state, _admin_token, kid_token, restricted_id, _library_id, _db) =
        restricted_fixture().await;
    let app = app(state);

    let res = app
        .clone()
        .oneshot(request(
            "GET",
            &format!("/api/v1/items/{restricted_id}/playback-state"),
            &kid_token,
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);

    let res = app
        .clone()
        .oneshot(request_json(
            "PUT",
            &format!("/api/v1/items/{restricted_id}/playback-state"),
            &kid_token,
            json!({"position_seconds": 100.0, "duration_seconds": 1000.0}),
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
}

/// The id of the fixture's non-restricted (G-rated) item.
fn allowed_item_id(items: &[mariner_core::MediaItem], restricted_id: String) -> ItemId {
    items
        .iter()
        .find(|i| i.id.as_str() != restricted_id)
        .expect("allowed item")
        .id
        .clone()
}

#[tokio::test]
async fn continue_watching_excludes_restricted_items() {
    let (state, _admin_token, kid_token, restricted_id, library_id, db) =
        restricted_fixture().await;
    let pool = db.pool.clone();

    let kid = state
        .user_service
        .find_by_username("kid")
        .await
        .expect("kid");
    let allowed = allowed_item_id(
        &media_item::find_by_library_id(&pool, library_id.clone())
            .await
            .expect("items"),
        restricted_id.clone(),
    );

    // Seed in-progress rows for the kid on both items (direct service calls
    // with no restriction — seeding, not use).
    state
        .playback_service
        .update_position(
            kid.id.clone(),
            ItemId::parse_str(&restricted_id).unwrap(),
            100.0,
            1000.0,
            false,
            None,
        )
        .await
        .expect("seed restricted row");
    state
        .playback_service
        .update_position(kid.id, allowed.clone(), 200.0, 1000.0, false, None)
        .await
        .expect("seed allowed row");

    let app = app(state);

    // Restricted user: only the allowed item is offered.
    let res = app
        .clone()
        .oneshot(request("GET", "/api/v1/continue-watching", &kid_token))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = body_json(res).await;
    let ids: Vec<String> = body
        .as_array()
        .expect("continue-watching returns a bare array")
        .iter()
        .map(|i| i["id"].as_str().expect("item id").to_owned())
        .collect();
    assert!(ids.contains(&allowed.to_string()));
    assert!(
        !ids.contains(&restricted_id),
        "restricted item must not appear in continue-watching: {ids:?}"
    );

    // After the PIN override, the restricted item is offered again.
    let res = app
        .clone()
        .oneshot(request_json(
            "POST",
            "/api/v1/auth/pin-override",
            &kid_token,
            json!({"pin": "1234"}),
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    let res = app
        .clone()
        .oneshot(request("GET", "/api/v1/continue-watching", &kid_token))
        .await
        .unwrap();
    let ids: Vec<String> = body_json(res)
        .await
        .as_array()
        .expect("array")
        .iter()
        .map(|i| i["id"].as_str().expect("item id").to_owned())
        .collect();
    assert!(
        ids.contains(&restricted_id),
        "after a valid PIN the restricted row is offered again: {ids:?}"
    );
}

#[tokio::test]
async fn next_up_suppresses_restricted_episode() {
    let db = test_db().await;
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
    let kid = state
        .user_service
        .create_user("kid", "kidpass1", None, false)
        .await
        .expect("create kid");
    state
        .user_service
        .update_user(kid.id.clone(), None, false, Some("PG-13"), Some("1234"))
        .await
        .expect("set restriction");
    let kid_id = kid.id.clone();
    let kid_token = state
        .auth_service
        .create_session(kid.id)
        .await
        .expect("kid session");

    let t = now_secs();
    let lib = mariner_core::test_support::seed_library(
        &db.handle,
        &format!("nextup_lib_{t}"),
        LibraryType::Tv,
        "",
    )
    .await;
    //  the kid needs an explicit grant before any content surface
    // serves the library (the test exercises the parental suppression, not
    // the grant gate).
    state
        .user_service
        .grant_library(kid_id, lib.id.clone())
        .await
        .expect("grant library");
    let show = mariner_core::test_support::seed_tv_show(&db.handle, &lib.id, "Show", None).await;
    let season = mariner_core::test_support::seed_tv_season(&db.handle, &show.id, 1).await;

    // s01e01 (PG — allowed) then s01e02 (R — restricted next-up).
    let e1 = mariner_core::test_support::seed_media_item_with(
        &db.handle,
        &lib.id,
        "/tv/show/s01e01.mkv",
        mariner_core::test_support::SeedMediaItemOptions {
            size: 1024,
            season_id: Some(season.id.clone()),
            episode_number: Some(1),
            ..Default::default()
        },
    )
    .await;
    let e2 = mariner_core::test_support::seed_media_item_with(
        &db.handle,
        &lib.id,
        "/tv/show/s01e02.mkv",
        mariner_core::test_support::SeedMediaItemOptions {
            size: 1024,
            season_id: Some(season.id.clone()),
            episode_number: Some(2),
            ..Default::default()
        },
    )
    .await;

    for (item_id, title, rating) in [
        (e1.id.clone(), "S01E01", Some("PG")),
        (e2.id.clone(), "S01E02", Some("R")),
    ] {
        mariner_core::test_support::insert_media_metadata(
            &db.handle,
            &NewMediaMetadata::builder()
                .media_item_id(item_id)
                .title(title.to_owned())
                .content_rating(rating.map(str::to_owned))
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("valid NewMediaMetadata"),
        )
        .await
        .expect("seed metadata");
    }

    let app = app(state);

    // Restricted: the next episode (R) is suppressed → 204, as if the show
    // had ended.
    let res = app
        .clone()
        .oneshot(request(
            "GET",
            &format!("/api/v1/items/{}/next-up", e1.id),
            &kid_token,
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NO_CONTENT);

    // Admin: the next episode resolves normally → 200 with e2.
    let res = app
        .clone()
        .oneshot(request(
            "GET",
            &format!("/api/v1/items/{}/next-up", e1.id),
            &admin_token,
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = body_json(res).await;
    assert_eq!(body["id"], e2.id.to_string());
}

#[tokio::test]
async fn collection_items_exclude_restricted_items() {
    let (state, admin_token, kid_token, restricted_id, library_id, db) = restricted_fixture().await;
    let pool = db.pool.clone();
    let kid_id = state
        .auth_service
        .validate_session(&kid_token)
        .await
        .expect("kid session")
        .user
        .id;
    let admin_id = state
        .auth_service
        .validate_session(&admin_token)
        .await
        .expect("admin session")
        .user
        .id;
    let allowed = allowed_item_id(
        &media_item::find_by_library_id(&pool, library_id)
            .await
            .expect("items"),
        restricted_id.clone(),
    );

    // Collections are owner-private: the collection belongs to the kid so the
    // kid can read it, while the admin (who bypasses ownership) seeds both
    // memberships — including the R-rated one the kid must not see.
    let collection = state
        .collection_service
        .create(kid_id, "Test Collection")
        .await
        .expect("create collection");
    let admin_viewer = mariner_core::services::Viewer::admin(admin_id);
    state
        .collection_service
        .add_item(
            collection.id.clone(),
            Some(allowed.clone()),
            None,
            &admin_viewer,
        )
        .await
        .expect("add allowed");
    state
        .collection_service
        .add_item(
            collection.id.clone(),
            Some(ItemId::parse_str(&restricted_id).unwrap()),
            None,
            &admin_viewer,
        )
        .await
        .expect("add restricted");

    let app = app(state);
    let res = app
        .clone()
        .oneshot(request(
            "GET",
            &format!("/api/v1/collections/{}/items", collection.id),
            &kid_token,
        ))
        .await
        .unwrap();
    let ids = item_ids(&body_json(res).await);
    assert!(ids.contains(&allowed.to_string()));
    assert!(
        !ids.contains(&restricted_id),
        "restricted item must be absent from collection items: {ids:?}"
    );
}

#[tokio::test]
async fn favorites_exclude_restricted_items() {
    let (state, _admin_token, kid_token, restricted_id, library_id, db) =
        restricted_fixture().await;
    let pool = db.pool.clone();
    let kid_id = state
        .auth_service
        .validate_session(&kid_token)
        .await
        .expect("kid session")
        .user
        .id;
    let allowed = allowed_item_id(
        &media_item::find_by_library_id(&pool, library_id.clone())
            .await
            .expect("items"),
        restricted_id.clone(),
    );

    let viewer = Viewer::standard(
        kid_id.clone(),
        Some(ContentRestriction::from_max_rating("PG-13")),
        vec![library_id.clone()],
    );
    state
        .favorite_service
        .add(&viewer, allowed.clone())
        .await
        .expect("favorite allowed");
    // Favoriting an above-ceiling item is refused outright (404, no existence
    // leak), so the listing's own filter is proved with a row seeded below it.
    assert!(
        state
            .favorite_service
            .add(&viewer, ItemId::parse_str(&restricted_id).unwrap())
            .await
            .is_err(),
        "favoriting a restricted item must report it as not found"
    );
    mariner_core::models::favorite::add(
        &pool,
        &db.handle,
        kid_id.clone(),
        ItemId::parse_str(&restricted_id).unwrap(),
    )
    .await
    .expect("seed restricted favorite");

    let app = app(state);
    let res = app
        .clone()
        .oneshot(request("GET", "/api/v1/favorites", &kid_token))
        .await
        .unwrap();
    let ids = item_ids(&body_json(res).await);
    assert!(ids.contains(&allowed.to_string()));
    assert!(
        !ids.contains(&restricted_id),
        "restricted item must be absent from favorites: {ids:?}"
    );
}

#[tokio::test]
async fn pin_override_locks_after_repeated_wrong_attempts() {
    let (state, _admin_token, kid_token, _restricted_id, _library_id, _db) =
        restricted_fixture().await;
    let app = app(state);

    // MAX_PIN_ATTEMPTS wrong attempts, then the endpoint returns 429.
    for _ in 0..mariner_core::services::user::MAX_PIN_ATTEMPTS - 1 {
        let res = app
            .clone()
            .oneshot(request_json(
                "POST",
                "/api/v1/auth/pin-override",
                &kid_token,
                json!({"pin": "0000"}),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }
    let res = app
        .clone()
        .oneshot(request_json(
            "POST",
            "/api/v1/auth/pin-override",
            &kid_token,
            json!({"pin": "0000"}),
        ))
        .await
        .unwrap();
    assert_eq!(
        res.status(),
        StatusCode::TOO_MANY_REQUESTS,
        "the PIN override must lock after repeated wrong attempts"
    );

    // Even the correct PIN is rejected while locked.
    let res = app
        .clone()
        .oneshot(request_json(
            "POST",
            "/api/v1/auth/pin-override",
            &kid_token,
            json!({"pin": "1234"}),
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::TOO_MANY_REQUESTS);
}

#[tokio::test]
async fn membership_endpoints_cannot_enumerate_restricted_items() {
    let (state, _admin_token, kid_token, restricted_id, _library_id, _db) =
        restricted_fixture().await;
    let kid_id = state
        .auth_service
        .validate_session(&kid_token)
        .await
        .expect("kid session")
        .user
        .id;

    // The collection belongs to the kid, so the 404 below can only come from
    // the restricted-item check — never from the ownership guard.
    let collection = state
        .collection_service
        .create(kid_id, "Enum Probe")
        .await
        .expect("create collection");

    let app = app(state);

    // PUT /favorites/{id} on a restricted item → 404 (not a silent success
    // that would confirm the item exists).
    let res = app
        .clone()
        .oneshot(request(
            "PUT",
            &format!("/api/v1/favorites/{restricted_id}"),
            &kid_token,
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);

    // Same for adding a restricted item to a collection.
    let res = app
        .clone()
        .oneshot(request_json(
            "POST",
            &format!("/api/v1/collections/{}/items", collection.id),
            &kid_token,
            json!({"media_item_id": restricted_id}),
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn metadata_override_endpoints_are_blocked_for_restricted_items() {
    let (state, _admin_token, kid_token, restricted_id, _library_id, _db) =
        restricted_fixture().await;
    let app = app(state);

    // The raw metadata view must not leak restricted item details.
    let res = app
        .clone()
        .oneshot(request(
            "GET",
            &format!("/api/v1/items/{restricted_id}/metadata"),
            &kid_token,
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);

    // Metadata writes are admin-only (manual curation), so a standard/kid
    // account is refused with 403 before any item is resolved — no
    // enumeration or mutation vector.
    let res = app
        .clone()
        .oneshot(request_json(
            "PUT",
            &format!("/api/v1/items/{restricted_id}/metadata"),
            &kid_token,
            json!({"field_name": "title", "value": "Hacked"}),
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::FORBIDDEN);

    let res = app
        .clone()
        .oneshot(request_json(
            "DELETE",
            &format!("/api/v1/items/{restricted_id}/metadata"),
            &kid_token,
            json!({"field_name": "title"}),
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::FORBIDDEN);
}
