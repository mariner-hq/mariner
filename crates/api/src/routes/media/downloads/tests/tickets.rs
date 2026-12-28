use super::*;
use crate::test_helpers::standard_user_state;
use axum::body::to_bytes;
use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

async fn request(
    app: &Router,
    method: &str,
    path: &str,
    bearer: &str,
    headers: &[(&str, &str)],
) -> Response {
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header("authorization", format!("Bearer {bearer}"));
    for (name, value) in headers {
        builder = builder.header(*name, *value);
    }
    app.clone()
        .oneshot(builder.body(Body::empty()).unwrap())
        .await
        .unwrap()
}

async fn issue(app: &Router, base: &str, session: &str) -> Value {
    let response = request(app, "POST", &format!("{base}/ticket"), session, &[]).await;
    assert_eq!(response.headers()["x-mariner-download-tickets"], "1");
    assert_eq!(response.headers()["cache-control"], "private, no-store");
    if response.status() == StatusCode::OK {
        return body_json(response).await;
    }
    assert_eq!(response.status(), StatusCode::ACCEPTED);
    assert_eq!(response.headers()["retry-after"], "2");
    let pending = body_json(response).await;
    let token = pending["token"].as_str().unwrap();
    assert_eq!(
        request(app, "GET", &format!("{base}/transfer"), token, &[])
            .await
            .status(),
        401
    );
    let ready = request(app, "GET", &format!("{base}/ticket/ready"), token, &[]).await;
    assert_eq!(ready.status(), 200);
    assert_eq!(ready.headers()["cache-control"], "private, no-store");
    body_json(ready).await
}

async fn transfer(app: &Router, base: &str, ticket: &Value, range: &str) -> Response {
    request(
        app,
        "GET",
        &format!("{base}/transfer"),
        ticket["token"].as_str().unwrap(),
        &[
            ("range", range),
            ("if-match", ticket["etag"].as_str().unwrap()),
        ],
    )
    .await
}

#[tokio::test]
async fn socket_disconnect_then_restart_resumes_exact_original_bytes() {
    let (state, session, db) = authenticated_test_state().await;
    let (item, dir) = seed_item(&db, "interrupted").await;
    let original: Vec<u8> = (0..4_500_001).map(|i| (i % 251) as u8).collect();
    std::fs::write(dir.path().join("interrupted.mkv"), &original).unwrap();
    let base = format!("/api/v1/items/{item}/download/original");
    let app = router().with_state(state);
    let start = std::time::Instant::now();
    let pending = request(&app, "POST", &format!("{base}/ticket"), &session, &[]).await;
    assert_eq!(pending.status(), 202);
    let minted = start.elapsed();
    let token = body_json(pending).await;
    let response = request(
        &app,
        "GET",
        &format!("{base}/ticket/ready"),
        token["token"].as_str().unwrap(),
        &[],
    )
    .await;
    let ticket = body_json(response).await;
    eprintln!(
        "4,500,001 bytes: cold mint {minted:?}, ready {:?}",
        start.elapsed()
    );
    assert_eq!(ticket["file_size"], original.len());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let mut socket = tokio::net::TcpStream::connect(addr).await.unwrap();
    let get = format!(
        "GET {base}/transfer HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {}\r\nIf-Match: {}\r\n\r\n",
        ticket["token"].as_str().unwrap(),
        ticket["etag"].as_str().unwrap()
    );
    socket.write_all(get.as_bytes()).await.unwrap();
    let mut partial = vec![0; 1_234_567];
    socket.read_exact(&mut partial).await.unwrap();
    drop(socket);
    server.abort();
    assert!(partial.starts_with(b"HTTP/1.1 200"));
    let offset = partial.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
    let mut saved = partial.split_off(offset);
    let restarted = router()
        .with_state(crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle));
    assert_eq!(
        transfer(&restarted, &base, &ticket, "bytes=0-")
            .await
            .status(),
        401
    );
    let refreshed = issue(&restarted, &base, &session).await;
    assert_eq!(refreshed["etag"], ticket["etag"]);
    let res = transfer(
        &restarted,
        &base,
        &refreshed,
        &format!("bytes={}-", saved.len()),
    )
    .await;
    assert_eq!(res.status(), 206);
    assert_eq!(
        res.headers()["content-range"],
        format!(
            "bytes {}-{}/{}",
            saved.len(),
            original.len() - 1,
            original.len()
        )
    );
    assert_eq!(res.headers()["etag"], ticket["etag"].as_str().unwrap());
    saved.extend(to_bytes(res.into_body(), original.len()).await.unwrap());
    assert!(saved == original);
}

#[tokio::test]
async fn rejects_weak_missing_and_mismatched_validators_and_same_size_mutation() {
    let (state, session, db) = authenticated_test_state().await;
    let (item, dir) = seed_item(&db, "rewrite").await;
    let base = format!("/api/v1/items/{item}/download/original");
    let path = format!("{base}/transfer");
    let app = router().with_state(state);
    let ticket = issue(&app, &base, &session).await;
    let token = ticket["token"].as_str().unwrap();
    let etag = ticket["etag"].as_str().unwrap();
    assert_eq!(
        etag,
        "\"4d4823794cbed3c4ee0bbc684c8f66e1dfd5afa6f078d494ce254ec5a4671753\""
    );
    assert_eq!(request(&app, "GET", &path, token, &[]).await.status(), 428);
    for wrong in ["*", "\"stale\"", &format!("W/{etag}")] {
        assert_eq!(
            request(&app, "GET", &path, token, &[("if-match", wrong)])
                .await
                .status(),
            412
        );
    }
    let full = request(
        &app,
        "GET",
        &path,
        token,
        &[
            ("if-match", etag),
            ("if-range", "\"old\""),
            ("range", "bytes=3-"),
        ],
    )
    .await;
    assert_eq!(full.status(), 200);
    assert_eq!(
        to_bytes(full.into_body(), 12).await.unwrap(),
        "source bytes"
    );
    for range in ["bytes=12-", "bytes=0-1,4-5", "bytes=-0"] {
        let res = transfer(&app, &base, &ticket, range).await;
        assert_eq!(res.status(), 416);
        assert_eq!(res.headers()["content-range"], "bytes */12");
    }
    let opened = transfer(&app, &base, &ticket, "bytes=2-6").await;
    assert_eq!(opened.status(), 206);
    let file = dir.path().join("rewrite.mkv");
    let modified = file.metadata().unwrap().modified().unwrap();
    std::fs::write(&file, b"edited bytes").unwrap();
    std::fs::File::options()
        .write(true)
        .open(&file)
        .unwrap()
        .set_modified(modified)
        .unwrap();
    assert!(to_bytes(opened.into_body(), 12).await.is_err());
    assert_eq!(
        transfer(&app, &base, &ticket, "bytes=2-6").await.status(),
        412
    );
    let fresh = issue(&app, &base, &session).await;
    assert_ne!(fresh["etag"], ticket["etag"]);
    assert_eq!(
        to_bytes(
            transfer(&app, &base, &fresh, "bytes=2-6").await.into_body(),
            5
        )
        .await
        .unwrap(),
        "ited "
    );
}

#[tokio::test]
async fn transfer_grants_are_isolated_and_live_access_is_required() {
    let db = mariner_core::test_support::test_db().await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("video.mkv");
    std::fs::write(&path, "original").unwrap();
    let lib = seed_library(&db.handle, "private", LibraryType::Movie, "").await;
    let item = seed_media_item(&db.handle, &lib.id, &path.to_string_lossy()).await;
    let (state, session) = standard_user_state(&db, std::slice::from_ref(&lib.id), None).await;
    let viewer = state
        .auth_service
        .validate_session(&session)
        .await
        .unwrap()
        .user
        .id;
    let second = state
        .auth_service
        .create_session(viewer.clone())
        .await
        .unwrap();
    let base = format!("/api/v1/items/{}/download/original", item.id);
    let app = router().with_state(state.clone());
    let ticket = issue(&app, &base, &session).await;
    let other = issue(&app, &base, &second).await;
    let token = ticket["token"].as_str().unwrap();
    assert_eq!(
        request(&app, "GET", "/api/v1/downloads", token, &[])
            .await
            .status(),
        401
    );
    assert_eq!(
        request(&app, "GET", &format!("{base}/ticket/ready"), token, &[])
            .await
            .status(),
        401
    );
    assert_eq!(
        request(&app, "GET", &format!("{base}/transfer"), &session, &[])
            .await
            .status(),
        401
    );
    assert_eq!(
        transfer(
            &app,
            &format!("/api/v1/items/{}/download/original", ItemId::new()),
            &ticket,
            "bytes=0-"
        )
        .await
        .status(),
        401
    );
    assert_eq!(
        request(&app, "DELETE", &format!("{base}/ticket"), &second, &[])
            .await
            .status(),
        204
    );
    assert_eq!(
        transfer(&app, &base, &other, "bytes=0-").await.status(),
        401
    );
    assert_eq!(
        transfer(&app, &base, &ticket, "bytes=0-").await.status(),
        206
    );
    state
        .user_service
        .revoke_library(viewer.clone(), lib.id.clone())
        .await
        .unwrap();
    assert_eq!(
        transfer(&app, &base, &ticket, "bytes=0-").await.status(),
        404
    );
    state
        .user_service
        .grant_library(viewer, lib.id)
        .await
        .unwrap();
    state.auth_service.destroy_session(&session).await.unwrap();
    assert_eq!(
        transfer(&app, &base, &ticket, "bytes=0-").await.status(),
        401
    );
}

#[tokio::test]
async fn prepared_is_owner_gated_refreshable_and_invalid_after_eviction() {
    let (state, session, db) = authenticated_test_state().await;
    let (item, _dir) = seed_item(&db, "prepared").await;
    let owner = state
        .auth_service
        .validate_session(&session)
        .await
        .unwrap()
        .user
        .id;
    let (id, dir) = seed_download(&db, owner, item.clone(), true).await;
    let base = format!("/api/v1/downloads/{id}/file");
    let stranger = seed_user(&db.handle, "other", false).await;
    let other = state
        .auth_service
        .create_session(stranger.id)
        .await
        .unwrap();
    let app = router().with_state(state);
    assert_eq!(
        request(&app, "POST", &format!("{base}/ticket"), &other, &[])
            .await
            .status(),
        404
    );
    let ticket = issue(&app, &base, &session).await;
    let refresh = issue(&app, &base, &session).await;
    assert_eq!(refresh["etag"], ticket["etag"]);
    assert_ne!(refresh["token"], ticket["token"]);
    assert_eq!(
        transfer(
            &app,
            &format!("/api/v1/items/{item}/download/original"),
            &ticket,
            "bytes=2-"
        )
        .await
        .status(),
        401
    );
    let mut bytes = to_bytes(
        transfer(&app, &base, &ticket, "bytes=0-4")
            .await
            .into_body(),
        5,
    )
    .await
    .unwrap()
    .to_vec();
    bytes.extend(
        to_bytes(
            transfer(&app, &base, &refresh, "bytes=5-")
                .await
                .into_body(),
            9,
        )
        .await
        .unwrap(),
    );
    assert_eq!(bytes, b"prepared bytes");
    std::fs::remove_file(dir.path().join("copy.mp4")).unwrap();
    assert_eq!(
        transfer(&app, &base, &ticket, "bytes=5-").await.status(),
        404
    );
    let missing = request(&app, "POST", &format!("{base}/ticket"), &session, &[]).await;
    assert_eq!(missing.status(), 404);
    assert_eq!(missing.headers()["x-mariner-download-tickets"], "1");
}
