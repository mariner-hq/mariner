use super::*;
use axum::body::to_bytes;
use serde_json::{Value, json};
use std::time::Duration;

#[tokio::test]
async fn stream_started_once_per_grant_even_across_ranges() {
    let db = test_support::test_db().await;
    let (mut state, item, token, _cache, _dir) = remux_test_state(&db, &[9; 1024]).await;
    let (tx, rx) = tokio::sync::broadcast::channel(16);
    state
        .events
        .subscribe(mariner_core::event_subscribers::SseSubscriber::new(tx));
    let app = crate::create_router(state, vec![]);
    for expected in 1..=2 {
        let (url, _) = mint(&app, &item, &token, DIRECT).await;
        assert_eq!(send(&app, Request::head(&url), "").await.status(), 200);
        assert_eq!(
            send(&app, Request::get(&url).header(RANGE, "bytes=5000-"), "")
                .await
                .status(),
            416
        );
        assert_eq!(rx.len(), expected - 1);
        for range in ["bytes=0-9", "bytes=10-19", "bytes=10-19"] {
            assert_eq!(
                send(&app, Request::get(&url).header(RANGE, range), "")
                    .await
                    .status(),
                206
            );
        }
        assert_eq!(rx.len(), expected);
    }
}

#[tokio::test]
async fn stream_started_requires_successful_response_and_dedups_ranges() {
    let db = test_support::test_db().await;
    let (mut state, item, token, _cache, _dir) = remux_test_state(&db, &[9; 1024]).await;
    let (tx, rx) = tokio::sync::broadcast::channel(16);
    state
        .events
        .subscribe(mariner_core::event_subscribers::SseSubscriber::new(tx));
    let app = crate::create_router(state, vec![]);
    let url = format!("/api/v1/items/{item}/stream?playback_sync=true");
    for (range, status, count) in [
        ("bytes=2000-", 416, 0),
        ("bytes=0-9", 206, 1),
        ("bytes=10-19", 206, 1),
    ] {
        assert_eq!(
            send(
                &app,
                Request::get(&url)
                    .header(header::AUTHORIZATION, format!("Bearer {token}"))
                    .header(RANGE, range),
                ""
            )
            .await
            .status(),
            status
        );
        assert_eq!(rx.len(), count);
    }
}

#[tokio::test]
async fn grant_anchor_matches_delivery_limit() {
    let db = test_support::test_db().await;
    let (mut state, item, token, _cache, _dir) = remux_test_state(&db, &[9; 1024]).await;
    let (tx, mut rx) = tokio::sync::broadcast::channel(16);
    state
        .events
        .subscribe(mariner_core::event_subscribers::SseSubscriber::new(tx));
    let app = crate::create_router(state, vec![]);
    let (url,_) = mint(
        &app,&item,&token,
        r#"{"mode":"remux","container":"mp4","video_codec":"h264","audio_codec":"aac","start_seconds":1e30}"#,
    ).await;
    assert!(url.ends_with("start_seconds=315576000"));
    let seek = url.replace("start_seconds=315576000", "start_seconds=1e30");
    assert_eq!(send(&app, Request::get(&seek), "").await.status(), 200);
    let event = rx.try_recv().unwrap();
    assert_eq!(event.name, "stream.started");
    let data: Value = serde_json::from_str(&event.payload).unwrap();
    assert_eq!(data["position_seconds"], 315576000.0);
}

#[tokio::test]
async fn audio_metadata_distinguishes_missing_from_io_failure() {
    let db = test_support::test_db().await;
    let (state, item, token, _cache, dir) = remux_test_state(&db, &[9; 1024]).await;
    let app = crate::create_router(state, vec![]);
    let path = dir.path().join("movie.mkv");
    std::fs::remove_file(&path).unwrap();
    let get = || {
        Request::get(format!(
            "/api/v1/items/{item}/stream?container=mp4&audio_codec=aac&audio_index=1"
        ))
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
    };
    assert_eq!(send(&app, get(), "").await.status(), 404);
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&path, &path).unwrap();
        assert_eq!(send(&app, get(), "").await.status(), 500);
    }
}

const DIRECT: &str =
    r#"{"mode":"direct","container":"matroska","video_codec":"h264","audio_codec":"aac"}"#;
const REMUX: &str = r#"{"mode":"remux","container":"mp4","video_codec":"h264","audio_codec":"aac","start_seconds":42}"#;

async fn send(app: &Router, req: axum::http::request::Builder, body: &'static str) -> Response {
    app.clone()
        .oneshot(req.body(Body::from(body)).unwrap())
        .await
        .unwrap()
}

fn control(path: &str, token: &str) -> axum::http::request::Builder {
    Request::post(path)
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header(header::CONTENT_TYPE, "application/json")
}

async fn json_body(response: Response) -> Value {
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers()[header::CACHE_CONTROL],
        "private, no-store"
    );
    serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap()
}

async fn mint(app: &Router, item: &ItemId, token: &str, body: &'static str) -> (String, String) {
    let response = send(
        app,
        control(&format!("/api/v1/items/{item}/playback-grants"), token),
        body,
    )
    .await;
    let grant = json_body(response).await;
    assert_eq!(grant["renew_after_seconds"], 300);
    assert_eq!(grant["expires_in_seconds"], 360);
    let url = grant["playback_url"].as_str().unwrap();
    assert!(!url.contains(token));
    (
        url.to_owned(),
        format!(
            "/api/v1/playback-grants/{}",
            grant["grant_id"].as_str().unwrap()
        ),
    )
}

async fn advance(seconds: u64) {
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(seconds)).await;
    tokio::time::resume();
}

#[tokio::test]
async fn native_ranges_retry_and_renew_without_a_second_writer() {
    let db = test_support::test_db().await;
    let (state, item, token, _cache, _dir) = remux_test_state(&db, &[9; 1024]).await;
    let user = state
        .auth_service
        .validate_session(&token)
        .await
        .unwrap()
        .user;
    let store = state.config_store.clone();
    let app = crate::create_router(state, vec![]);
    let path = format!("/api/v1/items/{item}/playback-grants");
    for request in [
        r#"{"mode":"remux","container":"mp4","video_codec":"h264","audio_codec":"aac","audio_index":0}"#,
        r#"{"mode":"remux","container":"mp4","video_codec":"h264","audio_codec":"aac","audio_index":4}"#,
    ] {
        assert_eq!(
            send(&app, control(&path, &token), request).await.status(),
            422
        );
    }
    let (selected, _) = mint(&app, &item, &token,
        r#"{"mode":"remux","container":"mp4","video_codec":"h264","audio_codec":"aac","audio_index":1}"#).await;
    assert_eq!(send(&app, Request::head(&selected), "").await.status(), 200);
    let (url, management) = mint(&app, &item, &token, DIRECT).await;
    let response = send(&app, Request::get(&url).header(header::ORIGIN, "null"), "").await;
    assert_eq!(response.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN], "*");
    assert!(
        !response
            .headers()
            .contains_key(header::ACCESS_CONTROL_ALLOW_CREDENTIALS)
    );
    assert_eq!(
        response.headers()[header::CACHE_CONTROL],
        "private, no-store"
    );
    assert_eq!(response.status(), 200);
    let open = response.into_body();
    advance(300).await;
    let def = store
        .defs()
        .iter()
        .find(|d| d.key == "streaming.playback_grant_renewal_seconds")
        .unwrap();
    assert!(def.hot);
    store.set(def, &json!(120)).unwrap();
    let renew = format!("{management}/renew");
    let timing = json_body(send(&app, control(&renew, &token), "").await).await;
    assert_eq!(
        timing,
        json!({"renew_after_seconds":120,"expires_in_seconds":180})
    );
    advance(70).await;
    assert_eq!(to_bytes(open, 1024).await.unwrap().len(), 1024);
    for range in ["bytes=900-", "bytes=900-", "bytes=0-123"] {
        let response = send(&app, Request::get(&url).header(RANGE, range), "").await;
        assert_eq!(response.status(), 206);
        assert_eq!(
            to_bytes(response.into_body(), 1024).await.unwrap().len(),
            124
        );
    }
    assert_eq!(
        send(&app, Request::get(&url).header(RANGE, "bytes=2000-"), "")
            .await
            .status(),
        416
    );
    let pending = send(&app, Request::get(&url), "").await;
    advance(111).await;
    assert!(to_bytes(pending.into_body(), 1024).await.is_err());
    assert_eq!(send(&app, Request::get(&url), "").await.status(), 401);
    assert_eq!(send(&app, control(&renew, &token), "").await.status(), 401);
    assert!(
        mariner_core::models::playback_state::find_by_user_and_item(&db.pool, user.id, item)
            .await
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn grant_management_requires_originating_bearer_and_media_requires_exact_scope() {
    let db = test_support::test_db().await;
    let (state, item, token, _cache, _dir) = remux_test_state(&db, &[9; 1024]).await;
    let user = state
        .auth_service
        .validate_session(&token)
        .await
        .unwrap()
        .user;
    let other = state.auth_service.create_session(user.id).await.unwrap();
    let app = crate::create_router(state, vec![]);
    let path = format!("/api/v1/items/{item}/playback-grants");
    for (method, suffix) in [(Method::POST, "/renew"), (Method::DELETE, "")] {
        let invalid = format!("/api/v1/playback-grants/invalid{suffix}");
        assert_eq!(
            send(&app, control(&invalid, &token).method(method), "")
                .await
                .status(),
            422
        );
    }
    assert_eq!(
        send(
            &app,
            Request::post(&path)
                .header(header::COOKIE, format!("mariner_session={token}"))
                .header(header::CONTENT_TYPE, "application/json"),
            DIRECT
        )
        .await
        .status(),
        401
    );
    assert_eq!(
        send(
            &app,
            control(&path, &token),
            r#"{"mode":"direct","container":"mp4","video_codec":"h264","audio_codec":"aac"}"#
        )
        .await
        .status(),
        422
    );
    let (url, management) = mint(&app, &item, &token, DIRECT).await;
    let cross = url.replace(&item.to_string(), &ItemId::new().to_string());
    assert_eq!(send(&app, Request::get(cross), "").await.status(), 401);
    assert_eq!(
        send(&app, Request::get(format!("{url}&container=mp4")), "")
            .await
            .status(),
        400
    );
    assert_eq!(
        send(&app, control(&format!("{management}/renew"), &other), "")
            .await
            .status(),
        401
    );
    for session in [&other, &token] {
        let response = send(
            &app,
            control(&management, session).method(Method::DELETE),
            "",
        )
        .await;
        assert_eq!(response.status(), 204);
        let expected = if session == &token { 401 } else { 200 };
        assert_eq!(send(&app, Request::get(&url), "").await.status(), expected);
    }
}

#[tokio::test]
async fn anonymous_preflight_is_limited_to_native_media() {
    let (app, item, _, _dir, _db) = test_app().await;
    for route in ["playback-stream", "stream", "playback-grants"] {
        let response = send(
            &app,
            Request::builder()
                .method(Method::OPTIONS)
                .uri(format!("/api/v1/items/{item}/{route}"))
                .header(header::ORIGIN, "null")
                .header(header::ACCESS_CONTROL_REQUEST_METHOD, "GET")
                .header(header::ACCESS_CONTROL_REQUEST_HEADERS, "range"),
            "",
        )
        .await;
        assert_eq!(
            response
                .headers()
                .contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN),
            route == "playback-stream"
        );
    }
}

struct AnchorRunner(tokio::sync::mpsc::UnboundedSender<f64>);

struct AudioRunner;

#[async_trait::async_trait]
impl mariner_core::services::RemuxRunner for AudioRunner {
    async fn remux(
        &self,
        _: &std::path::Path,
        _: &std::path::Path,
        _: f64,
        _: tokio_util::sync::CancellationToken,
    ) -> Result<(), mariner_core::services::RemuxRunError> {
        panic!("selected stream lost its audio map")
    }

    async fn remux_audio(
        &self,
        _: &std::path::Path,
        output: &std::path::Path,
        _: f64,
        index: Option<i64>,
        _: tokio_util::sync::CancellationToken,
    ) -> Result<(), mariner_core::services::RemuxRunError> {
        tokio::fs::write(output, index.unwrap().to_be_bytes())
            .await
            .unwrap();
        Ok(())
    }
}

#[tokio::test]
async fn native_grant_preserves_alternate_audio_on_range_and_rejects_replaced_source() {
    let db = test_support::test_db().await;
    let (state, item, token, _cache, dir) =
        remux_test_state_with_runner(&db, &[9; 1024], std::sync::Arc::new(AudioRunner)).await;
    let app = crate::create_router(state, vec![]);
    let (url, _) = mint(&app, &item, &token,
        r#"{"mode":"remux","container":"mp4","video_codec":"h264","audio_codec":"aac","audio_index":7}"#).await;
    let first = send(&app, Request::get(&url), "").await;
    assert_eq!(
        to_bytes(first.into_body(), 8).await.unwrap().as_ref(),
        &7_i64.to_be_bytes()
    );
    let range = send(&app, Request::get(&url).header(RANGE, "bytes=7-"), "").await;
    assert_eq!(range.status(), 206);
    assert_eq!(to_bytes(range.into_body(), 1).await.unwrap().as_ref(), &[7]);
    std::fs::write(dir.path().join("movie.mkv"), b"replacement").unwrap();
    assert_eq!(send(&app, Request::head(&url), "").await.status(), 422);
}

#[async_trait::async_trait]
impl mariner_core::services::RemuxRunner for AnchorRunner {
    async fn remux(
        &self,
        input: &std::path::Path,
        output: &std::path::Path,
        seconds: f64,
        cancel: tokio_util::sync::CancellationToken,
    ) -> Result<(), mariner_core::services::RemuxRunError> {
        self.0.send(seconds).unwrap();
        CopyRemuxRunner.remux(input, output, seconds, cancel).await
    }
}

#[tokio::test]
async fn remux_allows_head_and_distant_anchors_and_stops_on_revoke() {
    let db = test_support::test_db().await;
    let (tx, mut anchors) = tokio::sync::mpsc::unbounded_channel();
    let (state, item, token, _cache, _dir) =
        remux_test_state_with_runner(&db, &[9; 1024], std::sync::Arc::new(AnchorRunner(tx))).await;
    let app = crate::create_router(state, vec![]);
    let (url, management) = mint(&app, &item, &token, REMUX).await;
    assert!(url.ends_with("start_seconds=42"));
    let head = send(&app, Request::head(&url), "").await;
    assert_eq!(head.headers()[header::ACCEPT_RANGES], "none");
    let first = send(&app, Request::get(&url), "").await;
    assert_eq!(first.status(), 200);
    assert_eq!(to_bytes(first.into_body(), 1024).await.unwrap().len(), 1024);
    assert_eq!(anchors.try_recv().unwrap(), 42.0);
    let finalized = send(&app, Request::get(&url).header(RANGE, "bytes=900-"), "").await;
    assert_eq!(finalized.status(), 206);
    assert_eq!(
        finalized.headers()[header::CONTENT_RANGE],
        "bytes 900-1023/1024"
    );
    let distant = url.replace("start_seconds=42", "start_seconds=103");
    let response = send(&app, Request::get(distant), "").await;
    assert_eq!(response.status(), 200);
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(2), anchors.recv())
            .await
            .unwrap(),
        Some(103.0)
    );
    assert_eq!(
        send(
            &app,
            control(&management, &token).method(Method::DELETE),
            ""
        )
        .await
        .status(),
        204
    );
    assert!(to_bytes(response.into_body(), 1024).await.is_err());
    assert!(to_bytes(finalized.into_body(), 1024).await.is_err());
}

#[tokio::test]
async fn revocation_wakes_a_waiting_reader_without_invalidating_the_shared_producer() {
    use futures::StreamExt;
    use std::sync::Arc;
    use tokio::time::timeout;

    let db = test_support::test_db().await;
    let (started, mut runs) = tokio::sync::mpsc::channel(2);
    let release = Arc::new(tokio::sync::Notify::new());
    let runner = Arc::new(GatedRemuxRunner {
        started,
        release: Arc::clone(&release),
    });
    let (state, item, token, _cache, _dir) =
        remux_test_state_with_runner(&db, b"source", runner).await;
    let app = crate::create_router(state, vec![]);
    let (url, management) = mint(&app, &item, &token, REMUX).await;
    let mut data = send(&app, Request::get(url), "")
        .await
        .into_body()
        .into_data_stream();
    let bound = Duration::from_secs(3);
    timeout(bound, runs.recv()).await.unwrap().unwrap();
    let first = timeout(bound, data.next()).await.unwrap().unwrap().unwrap();
    assert_eq!(&first[..], b"growing-fmp4-bytes");
    let mut waiting = Box::pin(data.next());
    assert!(futures::poll!(&mut waiting).is_pending());
    let deleted = send(
        &app,
        control(&management, &token).method(Method::DELETE),
        "",
    )
    .await;
    assert_eq!(deleted.status(), 204);
    assert!(timeout(bound, waiting).await.unwrap().unwrap().is_err());
    let (fresh, _) = mint(&app, &item, &token, REMUX).await;
    let resumed = send(&app, Request::get(fresh), "").await;
    release.notify_one();
    assert_eq!(
        timeout(bound, to_bytes(resumed.into_body(), 1024))
            .await
            .unwrap()
            .unwrap(),
        first
    );
    assert!(runs.try_recv().is_err());
}

#[tokio::test]
async fn failed_native_remux_never_authorizes_a_transcode() {
    let db = test_support::test_db().await;
    let (state, item, token, _cache, dir) = remux_test_state(&db, &[9; 1024]).await;
    let mtime = std::fs::metadata(dir.path().join("movie.mkv"))
        .unwrap()
        .modified()
        .unwrap()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let target = state
        .remux_service
        .remux_path(&item, 1024, mtime as i64, 42.0);
    std::fs::create_dir_all(target.parent().unwrap()).unwrap();
    std::fs::write(RemuxService::failed_marker_for(&target), b"failed").unwrap();
    let app = crate::create_router(state, vec![]);
    let (url, _) = mint(&app, &item, &token, REMUX).await;
    assert_eq!(send(&app, Request::get(url), "").await.status(), 422);
}

#[test]
fn openapi_separates_management_credentials_from_native_reads() {
    let spec: Value = serde_json::from_str(&crate::openapi_json().unwrap()).unwrap();
    let paths = &spec["paths"];
    for (path, method) in [
        ("/api/v1/items/{id}/playback-grants", "post"),
        ("/api/v1/playback-grants/{grant_id}/renew", "post"),
        ("/api/v1/playback-grants/{grant_id}", "delete"),
    ] {
        assert_eq!(paths[path][method]["security"], json!([{"bearerAuth":[]}]));
    }
    let scheme = &spec["components"]["securitySchemes"]["playbackGrant"];
    assert_eq!(scheme["in"], "query");
    assert_eq!(scheme["name"], "grant");
    for method in ["get", "head"] {
        let responses = &paths["/api/v1/items/{id}/playback-stream"][method]["responses"];
        assert!(responses.get("403").is_none());
        assert!(
            responses["404"]["description"]
                .as_str()
                .unwrap()
                .contains("inaccessible")
        );
        assert_eq!(
            paths["/api/v1/items/{id}/playback-stream"][method]["security"],
            json!([{"playbackGrant":[]}])
        );
    }
}

#[tokio::test]
async fn viewer_restrictions_and_session_are_live_on_every_read() {
    let db = test_support::test_db().await;
    let (state, item, _admin, _cache, _dir) = remux_test_state(&db, &[9; 1024]).await;
    let library = mariner_core::models::media_item::find_by_id(&db.pool, item.clone())
        .await
        .unwrap()
        .library_id;
    let user = state
        .user_service
        .create_user("viewer", "password", None, false)
        .await
        .unwrap();
    let token = state
        .auth_service
        .create_session(user.id.clone())
        .await
        .unwrap();
    let app = crate::create_router(state.clone(), vec![]);
    state
        .user_service
        .grant_library(user.id.clone(), library.clone())
        .await
        .unwrap();
    let (url, management) = mint(&app, &item, &token, DIRECT).await;
    let open = send(&app, Request::get(&url), "").await;
    state
        .user_service
        .revoke_library(user.id.clone(), library.clone())
        .await
        .unwrap();
    assert_eq!(send(&app, Request::get(&url), "").await.status(), 404);
    assert_eq!(
        send(&app, control(&format!("{management}/renew"), &token), "")
            .await
            .status(),
        404
    );
    advance(16).await;
    assert!(to_bytes(open.into_body(), 1024).await.is_err());
    state
        .user_service
        .grant_library(user.id.clone(), library)
        .await
        .unwrap();
    test_support::insert_media_metadata(
        &db.handle,
        &mariner_core::NewMediaMetadata::builder()
            .media_item_id(item)
            .title("Movie".to_owned())
            .content_rating(Some("R".to_owned()))
            .created_at(1)
            .updated_at(1)
            .build()
            .unwrap(),
    )
    .await
    .unwrap();
    state
        .user_service
        .update_user(user.id, None, false, Some("PG"), Some("1234"))
        .await
        .unwrap();
    assert_eq!(send(&app, Request::get(&url), "").await.status(), 404);
    state
        .auth_service
        .activate_pin_override(&token)
        .await
        .unwrap();
    assert_eq!(send(&app, Request::get(&url), "").await.status(), 200);
    state.auth_service.destroy_session(&token).await.unwrap();
    assert_eq!(send(&app, Request::get(&url), "").await.status(), 401);
}
