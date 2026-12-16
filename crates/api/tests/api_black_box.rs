//! Black-box integration suite for the Mariner HTTP API: every test drives the
//! real router from [`api::create_router`] over `tower`'s in-process service
//! against a migrated SQLite DB, asserting only status, headers, and JSON.

// Integration-test targets are their own crate (not a `#[cfg(test)]` module),
// so clippy's `allow-*-in-tests` does not reach them. Failing loudly with
// `expect` is exactly the contract tests want — same allowance as
// `mariner_db::test_support`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use api::{AppState, create_router};
use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use axum::response::Response;
use http_body_util::BodyExt;
use mariner_core::services::{
    ImageService, MountHealth, MountHealthConfig, MountProbe, MountProbeError,
};
use mariner_core::test_support::{
    SeedMediaMetadata, TestDb, seed_item_image, seed_item_with_stored_poster, seed_library,
    seed_media_item, seed_media_metadata, seed_media_metadata_with, test_db,
};
use mariner_core::{ItemId, LibraryType};
use serde_json::{Value, json};
use std::sync::Arc;
use tower::util::ServiceExt;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// Password every seeded test account uses.
const PASSWORD: &str = "password";

/// Bytes the wiremock artwork origin serves — distinguishable from anything
/// the service could synthesize.
const PNG_BYTES: &[u8] = b"\x89PNG\r\n\x1a\nmariner-black-box-artwork";

/// The artwork cache's origin-body ceiling (10 MiB). Mirrors the private
/// constant in `mariner_core::services::catalog::image` — the black-box suite
/// asserts the observable behaviour, not the constant itself.
const MAX_IMAGE_BYTES: usize = 10 * 1024 * 1024;

// Harness

/// The canonical app state: a migrated test DB plus the WriteActor wired into
/// every service that has one.
fn base_state(db: &TestDb) -> AppState {
    AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle)
}

/// Issue a request through the full router. `body` is serialized as JSON when
/// present; `token` becomes the session cookie when present.
async fn call(
    app: &Router,
    method: Method,
    uri: &str,
    token: Option<&str>,
    body: Option<Value>,
    headers: &[(&str, &str)],
) -> Response {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(token) = token {
        builder = builder.header(header::COOKIE, format!("mariner_session={token}"));
    }
    if body.is_some() {
        builder = builder.header(header::CONTENT_TYPE, "application/json");
    }
    for (name, value) in headers {
        builder = builder.header(*name, *value);
    }
    let body = body.map_or_else(Body::empty, |value| Body::from(value.to_string()));
    let request = builder.body(body).expect("request must build");
    app.clone()
        .oneshot(request)
        .await
        .expect("router must answer every request")
}

/// Collect a response body and parse it as JSON.
async fn json_body(response: Response) -> Value {
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("response body must be collectable")
        .to_bytes();
    serde_json::from_slice(&bytes).expect("response body must be JSON")
}

/// Collect a response body as raw bytes.
async fn raw_body(response: Response) -> Vec<u8> {
    response
        .into_body()
        .collect()
        .await
        .expect("response body must be collectable")
        .to_bytes()
        .to_vec()
}

/// Log in over HTTP and return the session token from the response body.
///
/// Deliberately goes through `POST /api/v1/auth/login` rather than minting a
/// session directly: the suite exercises the real auth path, including the
/// `Set-Cookie`/body-token contract.
async fn login(app: &Router, username: &str) -> String {
    let response = call(
        app,
        Method::POST,
        "/api/v1/auth/login",
        None,
        Some(json!({ "username": username, "password": PASSWORD })),
        &[],
    )
    .await;
    assert_eq!(
        response.status(),
        StatusCode::OK,
        "login for '{username}' must succeed"
    );
    json_body(response).await["token"]
        .as_str()
        .expect("login response carries the session token")
        .to_owned()
}

/// Router + admin session + the test DB that keeps the temp directory alive.
async fn admin_app() -> (Router, String, TestDb) {
    let db = test_db().await;
    let state = base_state(&db);
    state
        .user_service
        .register_first_admin("admin", PASSWORD, None)
        .await
        .expect("register first admin");
    let app = create_router(state, Vec::new());
    let token = login(&app, "admin").await;
    (app, token, db)
}

/// Items spanning every visibility boundary the read paths must enforce.
struct ScopedItems {
    /// In the granted library, no content rating — visible.
    allowed: ItemId,
    /// In the granted library, rated above the viewer's ceiling — hidden.
    restricted: ItemId,
    /// In a library the viewer was never granted — hidden.
    foreign: ItemId,
}

/// Build a standard (non-admin) viewer granted exactly one library, capped at
/// `PG`, plus one visible item, one over-ceiling item, and one item in a
/// library the viewer cannot see.
async fn scoped_app() -> (Router, String, TestDb, ScopedItems) {
    let db = test_db().await;

    let granted_library = seed_library(&db.handle, "Granted", LibraryType::Movie, "").await;
    let other_library = seed_library(&db.handle, "Other", LibraryType::Movie, "").await;

    let allowed = seed_media_item(&db.handle, &granted_library.id, "/movies/allowed.mkv").await;
    seed_media_metadata(&db.handle, &allowed.id, "Allowed").await;

    let restricted =
        seed_media_item(&db.handle, &granted_library.id, "/movies/restricted.mkv").await;
    seed_media_metadata_with(
        &db.handle,
        &restricted.id,
        "Restricted",
        SeedMediaMetadata {
            content_rating: Some("R".to_owned()),
            ..SeedMediaMetadata::default()
        },
    )
    .await;

    let foreign = seed_media_item(&db.handle, &other_library.id, "/movies/foreign.mkv").await;
    seed_media_metadata(&db.handle, &foreign.id, "Foreign").await;

    let state = base_state(&db);
    state
        .user_service
        .register_first_admin("admin", PASSWORD, None)
        .await
        .expect("register first admin");

    let viewer = state
        .user_service
        .create_user("viewer", PASSWORD, None, false)
        .await
        .expect("create standard user");
    state
        .user_service
        .update_user(viewer.id.clone(), None, false, Some("PG"), None)
        .await
        .expect("apply content ceiling");
    state
        .user_service
        .grant_library(viewer.id, granted_library.id.clone())
        .await
        .expect("grant the viewer's library");

    let app = create_router(state, Vec::new());
    let token = login(&app, "viewer").await;

    let items = ScopedItems {
        allowed: allowed.id,
        restricted: restricted.id,
        foreign: foreign.id,
    };
    (app, token, db, items)
}

/// Router with a local artwork cache wired to an owner-controlled directory,
/// so tests can assert what did (and did not) get cached.
async fn image_app() -> (Router, String, TestDb, tempfile::TempDir) {
    let db = test_db().await;
    let cache_dir = tempfile::tempdir().expect("artwork cache tempdir");
    let state = base_state(&db).with_images(
        ImageService::new_for_test(db.pool.clone(), cache_dir.path().to_path_buf(), true)
            .with_write_actor(db.handle.clone()),
    );
    state
        .user_service
        .register_first_admin("admin", PASSWORD, None)
        .await
        .expect("register first admin");
    let app = create_router(state, Vec::new());
    let token = login(&app, "admin").await;
    (app, token, db, cache_dir)
}

// Authentication

#[tokio::test]
async fn unauthenticated_requests_are_rejected_with_401() {
    let (app, _token, _db) = admin_app().await;
    let item_id = ItemId::new();

    let cases = [
        (Method::GET, "/api/v1/libraries".to_owned()),
        (Method::POST, "/api/v1/browse".to_owned()),
        (Method::GET, format!("/api/v1/items/{item_id}")),
        (
            Method::GET,
            format!("/api/v1/items/{item_id}/images/poster"),
        ),
        (Method::GET, format!("/api/v1/items/{item_id}/stream")),
    ];

    for (method, uri) in cases {
        let body = (method == Method::POST).then(|| json!({ "scope": { "kind": "all" } }));
        let response = call(&app, method.clone(), &uri, None, body, &[]).await;
        assert_eq!(
            response.status(),
            StatusCode::UNAUTHORIZED,
            "{method} {uri} must reject anonymous callers"
        );
    }
}

#[tokio::test]
async fn invalid_session_cookie_is_rejected_with_401() {
    let (app, _token, _db) = admin_app().await;

    let response = call(
        &app,
        Method::GET,
        "/api/v1/libraries",
        Some("this-session-does-not-exist"),
        None,
        &[],
    )
    .await;

    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    let body = json_body(response).await;
    assert_eq!(body["code"], "unauthorized");
    assert_eq!(body["message"], "authentication required");
}

/// Assert the uniform 401 JSON contract shared by every auth failure.
async fn assert_uniform_unauthorized(response: Response, context: &str) {
    assert_eq!(
        response.status(),
        StatusCode::UNAUTHORIZED,
        "{context}: expected 401"
    );
    let body = json_body(response).await;
    assert_eq!(body["code"], "unauthorized", "{context}: wrong error code");
    assert_eq!(
        body["message"], "authentication required",
        "{context}: wrong error message"
    );
}

#[tokio::test]
async fn bearer_token_authenticates_and_logout_revokes_it() {
    let (app, token, _db) = admin_app().await;
    let bearer = format!("Bearer {token}");

    let ok = call(
        &app,
        Method::GET,
        "/api/v1/libraries",
        None,
        None,
        &[("authorization", &bearer)],
    )
    .await;
    assert_eq!(ok.status(), StatusCode::OK);

    let logout = call(
        &app,
        Method::POST,
        "/api/v1/auth/logout",
        None,
        None,
        &[("authorization", &bearer)],
    )
    .await;
    assert_eq!(logout.status(), StatusCode::OK);

    let revoked = call(
        &app,
        Method::GET,
        "/api/v1/libraries",
        None,
        None,
        &[("authorization", &bearer)],
    )
    .await;
    assert_uniform_unauthorized(revoked, "revoked bearer token").await;
}

#[tokio::test]
async fn missing_malformed_and_expired_bearer_tokens_are_rejected_with_401() {
    let (app, token, db) = admin_app().await;

    let missing = call(&app, Method::GET, "/api/v1/libraries", None, None, &[]).await;
    assert_uniform_unauthorized(missing, "missing credentials").await;

    for header in ["Bearer", "Bearer ", "Bearer not-a-session"] {
        let response = call(
            &app,
            Method::GET,
            "/api/v1/libraries",
            None,
            None,
            &[("authorization", header)],
        )
        .await;
        assert_uniform_unauthorized(response, &format!("bearer header {header:?}")).await;
    }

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

    let expired_bearer = call(
        &app,
        Method::GET,
        "/api/v1/libraries",
        None,
        None,
        &[("authorization", &format!("Bearer {expired_token}"))],
    )
    .await;
    assert_uniform_unauthorized(expired_bearer, "expired bearer token").await;

    let expired_cookie = call(
        &app,
        Method::GET,
        "/api/v1/libraries",
        Some(&expired_token),
        None,
        &[],
    )
    .await;
    assert_uniform_unauthorized(expired_cookie, "expired cookie session").await;
}

#[tokio::test]
async fn bearer_header_takes_precedence_over_cookie_and_never_falls_back() {
    let (app, token, _db) = admin_app().await;
    let bearer = format!("Bearer {token}");

    // A valid bearer wins even when the cookie carries a different (invalid) token.
    let bearer_wins = call(
        &app,
        Method::GET,
        "/api/v1/libraries",
        Some("not-a-session"),
        None,
        &[("authorization", &bearer)],
    )
    .await;
    assert_eq!(bearer_wins.status(), StatusCode::OK);

    // A malformed or non-matching bearer is the sole credential: no cookie fallback.
    for header in ["Bearer", "Bearer ", "Bearer not-a-session"] {
        let response = call(
            &app,
            Method::GET,
            "/api/v1/libraries",
            Some(&token),
            None,
            &[("authorization", header)],
        )
        .await;
        assert_uniform_unauthorized(
            response,
            &format!("invalid bearer {header:?} with a valid cookie"),
        )
        .await;
    }
}

#[tokio::test]
async fn cookie_authenticates_when_authorization_is_absent_or_non_bearer() {
    let (app, token, _db) = admin_app().await;

    let cookie_only = call(
        &app,
        Method::GET,
        "/api/v1/libraries",
        Some(&token),
        None,
        &[],
    )
    .await;
    assert_eq!(cookie_only.status(), StatusCode::OK);

    for header in ["Basic dXNlcjpwYXNz", "Digest username=admin"] {
        let fallback = call(
            &app,
            Method::GET,
            "/api/v1/libraries",
            Some(&token),
            None,
            &[("authorization", header)],
        )
        .await;
        assert_eq!(
            fallback.status(),
            StatusCode::OK,
            "non-bearer header {header:?} must fall back to the cookie"
        );

        let no_cookie = call(
            &app,
            Method::GET,
            "/api/v1/libraries",
            None,
            None,
            &[("authorization", header)],
        )
        .await;
        assert_uniform_unauthorized(
            no_cookie,
            &format!("non-bearer header {header:?} without a cookie"),
        )
        .await;
    }
}

// Browse

#[tokio::test]
async fn browse_returns_only_granted_under_ceiling_entries() {
    let (app, token, _db, items) = scoped_app().await;

    let response = call(
        &app,
        Method::POST,
        "/api/v1/browse",
        Some(&token),
        Some(json!({ "scope": { "kind": "all" }, "limit": 50 })),
        &[],
    )
    .await;

    assert_eq!(response.status(), StatusCode::OK);
    let body = json_body(response).await;
    assert_eq!(
        body["total"], 1,
        "only the granted, under-ceiling item is browsable: {body}"
    );

    let ids: Vec<String> = body["items"]
        .as_array()
        .expect("browse response carries an items array")
        .iter()
        .map(|entry| {
            entry["item"]["id"]
                .as_str()
                .expect("every entry carries its item id")
                .to_owned()
        })
        .collect();

    assert_eq!(ids, vec![items.allowed.to_string()]);
    assert!(!ids.contains(&items.restricted.to_string()));
    assert!(!ids.contains(&items.foreign.to_string()));
}

// Item detail

#[tokio::test]
async fn item_detail_returns_the_item_and_hides_everything_else() {
    let (app, token, _db, items) = scoped_app().await;

    let allowed_uri = format!("/api/v1/items/{}", items.allowed);
    let response = call(&app, Method::GET, &allowed_uri, Some(&token), None, &[]).await;
    assert_eq!(response.status(), StatusCode::OK);
    let body = json_body(response).await;
    assert_eq!(body["id"], items.allowed.to_string());
    assert_eq!(body["title"], "Allowed");

    // Over-ceiling, ungranted, and absent items all answer the same 404 — never
    // confirming existence.
    for hidden in [
        items.restricted.clone(),
        items.foreign.clone(),
        ItemId::new(),
    ] {
        let uri = format!("/api/v1/items/{hidden}");
        let response = call(&app, Method::GET, &uri, Some(&token), None, &[]).await;
        assert_eq!(
            response.status(),
            StatusCode::NOT_FOUND,
            "item {hidden} must not be visible to this viewer"
        );
        let body = json_body(response).await;
        assert_eq!(body["code"], "not_found", "404 body for {hidden}: {body}");
    }
}

// Artwork

#[tokio::test]
async fn artwork_is_fetched_from_origin_once_then_served_from_cache() {
    let (app, token, db, cache_dir) = image_app().await;

    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/poster.png"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(PNG_BYTES.to_vec(), "image/png"))
        .expect(1) // origin hit exactly once: later requests read the cache
        .mount(&server)
        .await;
    let origin = format!("{}/poster.png", server.uri());

    let library = seed_library(&db.handle, "Artwork", LibraryType::Movie, "").await;
    let item = seed_media_item(&db.handle, &library.id, "/movies/artwork.mkv").await;
    seed_media_metadata(&db.handle, &item.id, "Artwork").await;
    let image_id = seed_item_image(&db.handle, &item.id, "poster", &origin).await;

    let uri = format!("/api/v1/items/{}/images/poster", item.id);

    let response = call(&app, Method::GET, &uri, Some(&token), None, &[]).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers().get(header::CONTENT_TYPE),
        Some(&header::HeaderValue::from_static("image/png"))
    );
    assert_eq!(
        raw_body(response).await,
        PNG_BYTES,
        "served bytes must be the origin's"
    );

    let cached = cache_dir
        .path()
        .join(item.id.to_string())
        .join("poster")
        .join(&image_id);
    assert!(
        cached.is_file(),
        "a successful fetch must cache the artwork at {}",
        cached.display()
    );

    // Cache hit: same bytes; the mock's `expect(1)` proves no second fetch.
    let response = call(&app, Method::GET, &uri, Some(&token), None, &[]).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(raw_body(response).await, PNG_BYTES);
}

#[tokio::test]
async fn artwork_over_the_origin_body_cap_is_rejected_and_not_cached() {
    let (app, token, db, cache_dir) = image_app().await;

    let server = MockServer::start().await;
    let oversized = vec![0u8; MAX_IMAGE_BYTES + 1];
    Mock::given(method("GET"))
        .and(path("/oversized.png"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(oversized, "image/png"))
        .expect(1)
        .mount(&server)
        .await;
    let origin = format!("{}/oversized.png", server.uri());

    let library = seed_library(&db.handle, "Oversized", LibraryType::Movie, "").await;
    let item = seed_media_item(&db.handle, &library.id, "/movies/oversized.mkv").await;
    let image_id = seed_item_image(&db.handle, &item.id, "poster", &origin).await;

    let uri = format!("/api/v1/items/{}/images/poster", item.id);
    let response = call(&app, Method::GET, &uri, Some(&token), None, &[]).await;
    assert_eq!(
        response.status(),
        StatusCode::NOT_FOUND,
        "an origin body over the 10 MiB cap must not be served"
    );

    let cached = cache_dir
        .path()
        .join(item.id.to_string())
        .join("poster")
        .join(&image_id);
    assert!(
        !cached.exists(),
        "an over-cap body must never reach the cache ({})",
        cached.display()
    );
}

#[tokio::test]
async fn artwork_falls_back_to_a_redirect_when_the_origin_fails() {
    let (app, token, db, _cache_dir) = image_app().await;

    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/broken.jpg"))
        .respond_with(ResponseTemplate::new(500))
        .expect(1)
        .mount(&server)
        .await;
    let origin = format!("{}/broken.jpg", server.uri());

    // No image row, only the stored poster URL: the cache materialises the row,
    // the origin fails, so the route hotlinks instead.
    let item_id = seed_item_with_stored_poster(&db.handle, "Broken Poster", &origin).await;

    let uri = format!("/api/v1/items/{item_id}/images/poster");
    let response = call(&app, Method::GET, &uri, Some(&token), None, &[]).await;
    assert_eq!(response.status(), StatusCode::FOUND);
    assert_eq!(
        response.headers().get(header::LOCATION),
        Some(&header::HeaderValue::from_str(&origin).expect("valid origin header")),
        "the redirect must point at the origin the browser should hotlink"
    );
}

// Range streaming

#[tokio::test]
async fn stream_serves_ranges_and_rejects_unsatisfiable_ones() {
    let (app, token, db) = admin_app().await;
    let media_dir = tempfile::tempdir().expect("media tempdir");
    let media_path = media_dir.path().join("clip.mkv");
    let bytes: Vec<u8> = (0..64u8).collect();
    std::fs::write(&media_path, &bytes).expect("write media fixture");

    let library = seed_library(&db.handle, "Streaming", LibraryType::Movie, "").await;
    let item = seed_media_item(
        &db.handle,
        &library.id,
        media_path.to_str().expect("utf-8 temp path"),
    )
    .await;
    let uri = format!("/api/v1/items/{}/stream", item.id);

    let response = call(&app, Method::GET, &uri, Some(&token), None, &[]).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers().get(header::CONTENT_LENGTH),
        Some(&header::HeaderValue::from_str(&bytes.len().to_string()).expect("valid header"))
    );
    assert_eq!(raw_body(response).await, bytes);

    let response = call(
        &app,
        Method::GET,
        &uri,
        Some(&token),
        None,
        &[(header::RANGE.as_str(), "bytes=4-7")],
    )
    .await;
    assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(
        response.headers().get(header::CONTENT_RANGE),
        Some(
            &header::HeaderValue::from_str(&format!("bytes 4-7/{}", bytes.len()))
                .expect("valid content-range")
        )
    );
    assert_eq!(raw_body(response).await, bytes[4..=7]);

    // A range starting past EOF is unsatisfiable, never a truncated 200.
    let response = call(
        &app,
        Method::GET,
        &uri,
        Some(&token),
        None,
        &[(header::RANGE.as_str(), "bytes=1000-")],
    )
    .await;
    assert_eq!(response.status(), StatusCode::RANGE_NOT_SATISFIABLE);
    assert_eq!(
        response.headers().get(header::CONTENT_RANGE),
        Some(
            &header::HeaderValue::from_str(&format!("bytes */{}", bytes.len()))
                .expect("valid unsatisfied content-range")
        )
    );
}

// Prometheus metrics

/// Admin + standard viewer on the real router, both logged in over HTTP.
async fn app_with_admin_and_viewer() -> (Router, String, String, TestDb) {
    let db = test_db().await;
    let state = base_state(&db);
    state
        .user_service
        .register_first_admin("admin", PASSWORD, None)
        .await
        .expect("register first admin");
    state
        .user_service
        .create_user("viewer", PASSWORD, None, false)
        .await
        .expect("create standard user");
    let app = create_router(state, Vec::new());
    let admin = login(&app, "admin").await;
    let viewer = login(&app, "viewer").await;
    (app, admin, viewer, db)
}

#[tokio::test]
async fn metrics_endpoint_is_admin_only_and_returns_prometheus_text() {
    let (app, admin, viewer, _db) = app_with_admin_and_viewer().await;

    // A public request first so the per-route counter has a known series.
    let health = call(&app, Method::GET, "/api/v1/health", None, None, &[]).await;
    assert_eq!(health.status(), StatusCode::OK);

    let anonymous = call(&app, Method::GET, "/api/v1/metrics", None, None, &[]).await;
    assert_eq!(anonymous.status(), StatusCode::UNAUTHORIZED);
    let standard = call(
        &app,
        Method::GET,
        "/api/v1/metrics",
        Some(&viewer),
        None,
        &[],
    )
    .await;
    assert_eq!(standard.status(), StatusCode::FORBIDDEN);

    let response = call(
        &app,
        Method::GET,
        "/api/v1/metrics",
        Some(&admin),
        None,
        &[],
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers().get(header::CONTENT_TYPE),
        Some(&header::HeaderValue::from_static(
            "text/plain; version=0.0.4"
        ))
    );

    let text = String::from_utf8(raw_body(response).await).expect("metrics body is UTF-8");
    for metric in [
        "mariner_http_requests_total",
        "mariner_http_request_duration_seconds",
        "mariner_build_info",
        "mariner_process_uptime_seconds",
        "mariner_db_pool_connections",
        "mariner_hls_active_sessions",
        "mariner_job_queue_depth",
    ] {
        assert!(text.contains(metric), "missing {metric} in:\n{text}");
    }
    // The request served above must appear under its matched route template.
    assert!(
        text.contains(
            "mariner_http_requests_total{method=\"GET\",route=\"/api/v1/health\",status=\"200\"} 1"
        ),
        "{text}"
    );
}

#[tokio::test]
async fn metrics_labels_use_matched_route_templates_never_raw_paths() {
    let (app, admin, _viewer, _db) = app_with_admin_and_viewer().await;

    // The label must be the route template so the raw id (which may be
    // attacker-controlled) never reaches a metric label.
    let raw_item_id = "raw-item-id-must-not-leak";
    let response = call(
        &app,
        Method::GET,
        &format!("/api/v1/items/{raw_item_id}"),
        None,
        None,
        &[],
    )
    .await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

    // An unmatched API path is attributed to the bounded catch-all route.
    let raw_api_secret = "share-token-must-not-leak";
    let response = call(
        &app,
        Method::GET,
        &format!("/api/v1/no-such-route/{raw_api_secret}"),
        None,
        None,
        &[],
    )
    .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);

    let response = call(
        &app,
        Method::GET,
        "/api/v1/metrics",
        Some(&admin),
        None,
        &[],
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let text = String::from_utf8(raw_body(response).await).expect("metrics body is UTF-8");

    assert!(
        text.contains("route=\"/api/v1/items/:id\""),
        "parameterised route label missing:\n{text}"
    );
    assert!(
        text.contains("route=\"/api/*path\""),
        "catch-all route label missing:\n{text}"
    );
    assert!(!text.contains(raw_item_id), "raw path leaked:\n{text}");
    assert!(!text.contains(raw_api_secret), "raw path leaked:\n{text}");
}

// Library mount health (circuit breaker)

/// A probe that always fails: the library's mount is gone.
struct OfflineProbe;

#[async_trait::async_trait]
impl MountProbe for OfflineProbe {
    async fn probe(&self, _library_id: &mariner_core::LibraryId) -> Result<(), MountProbeError> {
        Err(MountProbeError::Failed("simulated dead mount".to_owned()))
    }
}

/// Build a state whose mount registry has an always-failing probe, with the
/// library's circuit already open.
async fn offline_library_app() -> (Router, String, mariner_core::LibraryId, TestDb) {
    let db = test_db().await;
    let library = seed_library(
        &db.handle,
        "Dead Mount",
        LibraryType::Movie,
        "/mnt/dead-mount",
    )
    .await;
    seed_media_item(&db.handle, &library.id, "/mnt/dead-mount/movie.mkv").await;

    let health = MountHealth::with_probe(MountHealthConfig::default(), Arc::new(OfflineProbe));
    assert!(
        health.probe_now(&library.id).await.is_err(),
        "a failing probe must open the circuit"
    );

    let state = base_state(&db).with_mount_health(health);
    state
        .user_service
        .register_first_admin("admin", PASSWORD, None)
        .await
        .expect("register first admin");
    let app = create_router(state, Vec::new());
    let token = login(&app, "admin").await;
    (app, token, library.id, db)
}

#[tokio::test]
async fn offline_library_listing_returns_503_instead_of_an_empty_page() {
    let (app, token, library_id, _db) = offline_library_app().await;

    let response = call(
        &app,
        Method::GET,
        &format!("/api/v1/libraries/{library_id}/items"),
        Some(&token),
        None,
        &[],
    )
    .await;

    assert_eq!(
        response.status(),
        StatusCode::SERVICE_UNAVAILABLE,
        "an offline mount must fail fast, never serve an empty listing"
    );
    let body = json_body(response).await;
    assert_eq!(body["code"], "service_unavailable");
}

#[tokio::test]
async fn scan_trigger_on_an_offline_library_returns_503() {
    let (app, token, library_id, _db) = offline_library_app().await;

    let response = call(
        &app,
        Method::POST,
        &format!("/api/v1/libraries/{library_id}/scan"),
        Some(&token),
        None,
        &[],
    )
    .await;

    assert_eq!(
        response.status(),
        StatusCode::SERVICE_UNAVAILABLE,
        "a scan against an open circuit must be refused before walking"
    );
    let body = json_body(response).await;
    assert_eq!(body["code"], "service_unavailable");
}

#[tokio::test]
async fn admin_mount_diagnostics_reports_the_open_circuit() {
    let (app, token, library_id, _db) = offline_library_app().await;

    let response = call(
        &app,
        Method::GET,
        "/api/v1/admin/library-mounts",
        Some(&token),
        None,
        &[],
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);

    let body = json_body(response).await;
    assert_eq!(body["enabled"], true);
    assert_eq!(body["mounts"][0]["library_id"], library_id.to_string());
    assert_eq!(body["mounts"][0]["state"], "offline");
    assert!(
        body["mounts"][0]["next_probe_at"].as_i64().is_some(),
        "an open circuit must expose its next retry"
    );
}

// Admin active playback-session diagnostics

/// Admin + standard viewer, one movie, one live HLS session, and one in-flight
/// remux job. Returns the router, both tokens, and the DB keep-alive.
async fn active_sessions_app() -> (Router, String, String, TestDb) {
    use mariner_core::services::{HlsSessionScope, HlsSourceIdentity, HlsTestSessionSeed};

    let db = test_db().await;
    let library = seed_library(&db.handle, "Movies", LibraryType::Movie, "/media/movies").await;
    let item = seed_media_item(&db.handle, &library.id, "/media/movies/film.mkv").await;
    seed_media_metadata(&db.handle, &item.id, "The Film").await;

    let state = base_state(&db);
    let admin = state
        .user_service
        .register_first_admin("admin", PASSWORD, None)
        .await
        .expect("register first admin");
    state
        .user_service
        .create_user("viewer", PASSWORD, None, false)
        .await
        .expect("create standard user");

    state
        .hls_service
        .register_test_session_for_diagnostics(HlsTestSessionSeed {
            session_id: "0f8fad5b-d9cb-469f-a165-70867728950e".to_owned(),
            item_id: item.id.clone(),
            library_id: library.id.clone(),
            scope: HlsSessionScope::User {
                user_id: admin.id.to_string(),
            },
            completed: false,
            producer_live: true,
            paused: false,
            transcode_pid: Some(4242),
            reader_count: 2,
            segments_served: 7,
            source: Some(HlsSourceIdentity {
                modified_unix_secs: 1_700_000_000,
                size_bytes: 9_000_000,
            }),
            start_seconds: 12.5,
        })
        .await;
    state
        .remux_service
        .register_test_in_flight(item.id, 1_234_567, 1_700_000_100, 42.0)
        .await;

    let app = create_router(state, Vec::new());
    let admin_token = login(&app, "admin").await;
    let viewer_token = login(&app, "viewer").await;
    (app, admin_token, viewer_token, db)
}

#[tokio::test]
async fn active_sessions_are_admin_only_and_report_plan_reason_and_pid() {
    let (app, admin_token, viewer_token, _db) = active_sessions_app().await;

    let anonymous = call(&app, Method::GET, "/api/v1/admin/sessions", None, None, &[]).await;
    assert_eq!(anonymous.status(), StatusCode::UNAUTHORIZED);
    let viewer = call(
        &app,
        Method::GET,
        "/api/v1/admin/sessions",
        Some(&viewer_token),
        None,
        &[],
    )
    .await;
    assert_eq!(viewer.status(), StatusCode::FORBIDDEN);

    let response = call(
        &app,
        Method::GET,
        "/api/v1/admin/sessions",
        Some(&admin_token),
        None,
        &[],
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let body = json_body(response).await;

    assert_eq!(body["limit"], 50);
    assert_eq!(body["total"], 2);
    assert_eq!(body["truncated"], false);
    assert_eq!(body["coverage"]["direct_play_sessions"], false);
    assert_eq!(body["coverage"]["http_transcode_sessions"], false);
    assert_eq!(body["coverage"]["offline_downloads"], false);

    let sessions = body["sessions"].as_array().expect("sessions array");
    assert_eq!(sessions.len(), 2);
    let hls = sessions
        .iter()
        .find(|session| session["kind"] == "hls")
        .expect("the HLS session is listed");
    assert_eq!(hls["plan"], "hls");
    assert_eq!(hls["reason"], "player_requested_adaptive_hls");
    assert_eq!(hls["pid"], 4242);
    assert_eq!(hls["reader_count"], 2);
    assert_eq!(hls["segments_served"], 7);
    assert_eq!(hls["paused"], false);
    assert_eq!(hls["permits"]["concurrency_slot"], true);
    assert_eq!(hls["source"]["size_bytes"], 9_000_000);
    assert_eq!(hls["source"]["mtime_unix_secs"], 1_700_000_000);
    assert_eq!(hls["item"]["title"], "The Film");
    assert_eq!(hls["item"]["library_name"], "Movies");
    assert_eq!(hls["scope"]["kind"], "user");
    assert_eq!(hls["scope"]["username"], "admin");

    let remux = sessions
        .iter()
        .find(|session| session["kind"] == "remux")
        .expect("the remux job is listed");
    assert_eq!(remux["plan"], "remux");
    assert_eq!(remux["reason"], "container_not_directly_playable");
    assert_eq!(remux["scope"]["kind"], "untracked");
    assert_eq!(remux["pid"], Value::Null);
    assert_eq!(remux["reader_count"], Value::Null);
    assert_eq!(remux["segments_served"], Value::Null);
    assert_eq!(remux["source"]["mtime_unix_secs"], 1_700_000_100);
}

#[tokio::test]
async fn active_sessions_response_leaks_no_paths_tokens_or_secrets() {
    let db = test_db().await;
    let library = seed_library(
        &db.handle,
        "Movies",
        LibraryType::Movie,
        "/srv/media/secret",
    )
    .await;
    let item = seed_media_item(&db.handle, &library.id, "/srv/media/secret/film.mkv").await;
    seed_media_metadata(&db.handle, &item.id, "The Film").await;

    let state = base_state(&db);
    state
        .user_service
        .register_first_admin("admin", PASSWORD, None)
        .await
        .expect("register first admin");
    state
        .hls_service
        .register_test_session_for_diagnostics(mariner_core::services::HlsTestSessionSeed {
            session_id: "7c1f5f30-5b3a-4f4a-9a60-0f0e0d0c0b0a".to_owned(),
            item_id: item.id,
            library_id: library.id,
            scope: mariner_core::services::HlsSessionScope::Guest,
            completed: false,
            producer_live: true,
            paused: false,
            transcode_pid: None,
            reader_count: 1,
            segments_served: 3,
            source: None,
            start_seconds: 0.0,
        })
        .await;
    let app = create_router(state, Vec::new());
    let token = login(&app, "admin").await;

    let response = call(
        &app,
        Method::GET,
        "/api/v1/admin/sessions",
        Some(&token),
        None,
        &[],
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let raw = raw_body(response).await;
    let text = String::from_utf8(raw).expect("JSON is UTF-8");
    assert!(
        !text.contains("/srv/media/secret"),
        "raw filesystem paths must never reach the response"
    );
    assert!(
        !text.contains("film.mkv"),
        "file names must never reach the response"
    );
    assert!(
        !text.contains("guest:") && !text.contains("00000000-0000-4000-8000"),
        "the guest share token/permit key must never reach the response"
    );
    assert!(!text.contains("password"));
    let body: Value = serde_json::from_str(&text).expect("body is JSON");
    assert_eq!(body["sessions"][0]["scope"]["kind"], "guest");
    assert_eq!(body["sessions"][0]["scope"]["user_id"], Value::Null);
    assert_eq!(body["sessions"][0]["scope"]["party_id"], Value::Null);
}

#[tokio::test]
async fn active_sessions_exclude_completed_sessions_and_report_the_cap() {
    use mariner_core::services::{HlsSessionScope, HlsTestSessionSeed, MAX_LISTED_SESSIONS};

    let db = test_db().await;
    let library = seed_library(&db.handle, "Movies", LibraryType::Movie, "/media/movies").await;
    let item = seed_media_item(&db.handle, &library.id, "/media/movies/film.mkv").await;
    seed_media_metadata(&db.handle, &item.id, "The Film").await;

    let state = base_state(&db);
    let admin = state
        .user_service
        .register_first_admin("admin", PASSWORD, None)
        .await
        .expect("register first admin");
    let seed = |session_id: String, completed: bool| HlsTestSessionSeed {
        session_id,
        item_id: item.id.clone(),
        library_id: library.id.clone(),
        scope: HlsSessionScope::User {
            user_id: admin.id.to_string(),
        },
        completed,
        producer_live: !completed,
        paused: false,
        transcode_pid: None,
        reader_count: 1,
        segments_served: 0,
        source: None,
        start_seconds: 0.0,
    };
    // One finished session that must not appear.
    state
        .hls_service
        .register_test_session_for_diagnostics(seed(
            "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa".to_owned(),
            true,
        ))
        .await;
    for index in 0..(MAX_LISTED_SESSIONS + 3) {
        state
            .hls_service
            .register_test_session_for_diagnostics(seed(
                format!("00000000-0000-4000-8000-{index:012}"),
                false,
            ))
            .await;
    }

    let app = create_router(state, Vec::new());
    let token = login(&app, "admin").await;
    let response = call(
        &app,
        Method::GET,
        "/api/v1/admin/sessions",
        Some(&token),
        None,
        &[],
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let body = json_body(response).await;
    assert_eq!(body["total"], MAX_LISTED_SESSIONS + 3);
    assert_eq!(body["truncated"], true);
    assert_eq!(body["limit"], MAX_LISTED_SESSIONS);
    assert_eq!(
        body["sessions"].as_array().expect("sessions").len(),
        MAX_LISTED_SESSIONS
    );
    let listed = body["sessions"]
        .as_array()
        .expect("sessions")
        .iter()
        .filter_map(|session| session["session_id"].as_str())
        .collect::<Vec<_>>();
    assert!(
        !listed.contains(&"aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa"),
        "a completed session must not be listed"
    );
}
