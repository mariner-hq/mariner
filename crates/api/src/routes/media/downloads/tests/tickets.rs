use super::*;
use crate::test_helpers::standard_user_state;
use axum::body::to_bytes;
use futures::StreamExt;
use serde_json::Value;
use std::time::{Duration, Instant};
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
    redeem(app, base, response).await
}

async fn redeem(app: &Router, base: &str, response: Response) -> Value {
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
async fn attempt_retries_share_capacity_and_only_targeted_readers_are_retired() {
    let (mut state, session, db) = authenticated_test_state().await;
    state.download_service =
        state
            .download_service
            .with_transfer_test_limits(|| {}, Duration::from_secs(10), 2, 8);
    let (item, _dir) = seed_item(&db, "attempt").await;
    let base = format!("/api/v1/items/{item}/download/original");
    let path = format!("{base}/ticket");
    let service = state.download_service.clone();
    let app = crate::create_router(state, vec![]);
    let send = async |method: &str, id: &str| {
        request(
            &app,
            method,
            &path,
            &session,
            &[("x-mariner-download-attempt", id)],
        )
        .await
    };
    let first = ItemId::new();
    let second = ItemId::new();
    let late = ItemId::new();
    assert_eq!(send("DELETE", late.as_str()).await.status(), 204);
    assert_eq!(send("POST", late.as_str()).await.status(), 409);
    let (a, b) = tokio::join!(send("POST", first.as_str()), send("POST", first.as_str()));
    let original = redeem(&app, &base, a).await;
    let retry = redeem(&app, &base, b).await;
    assert_eq!(original["expires_at"], retry["expires_at"]);
    assert_eq!(original["etag"], retry["etag"]);
    let replacement = redeem(&app, &base, send("POST", second.as_str()).await).await;
    // Both reservations are occupied. Lose consecutive responses, then
    // recover the final reservation without exhausting credential capacity.
    for _ in 0..4 {
        assert_eq!(send("POST", second.as_str()).await.status(), 200);
    }
    let recovered = redeem(&app, &base, send("POST", second.as_str()).await).await;
    assert_eq!(service.idle_transfer_counts().await, (4, 1));
    assert_eq!(
        transfer(&app, &base, &recovered, "bytes=0-").await.status(),
        206
    );
    assert_eq!(send("DELETE", "bad").await.status(), 422);
    for grant in [&original, &retry, &replacement] {
        assert_eq!(transfer(&app, &base, grant, "bytes=0-").await.status(), 206);
    }
    for _ in 0..2 {
        assert_eq!(send("DELETE", first.as_str()).await.status(), 204);
    }
    assert_eq!(send("POST", first.as_str()).await.status(), 409);
    for grant in [&original, &retry] {
        assert_eq!(transfer(&app, &base, grant, "bytes=0-").await.status(), 401);
    }
    assert_eq!(
        transfer(&app, &base, &replacement, "bytes=0-")
            .await
            .status(),
        206
    );
}

#[tokio::test]
async fn same_attempt_uuid_is_isolated_across_sessions_and_resources() {
    let (state, session, db) = authenticated_test_state().await;
    let owner = state
        .auth_service
        .validate_session(&session)
        .await
        .unwrap()
        .user
        .id;
    let second = state
        .auth_service
        .create_session(owner.clone())
        .await
        .unwrap();
    let (item, _dir) = seed_item(&db, "parallel").await;
    let (copy, cache) = seed_download(&db, owner, item.clone(), true).await;
    // Two independent attachments name the exact same path and generation.
    let lib = seed_library(&db.handle, "shared", LibraryType::Movie, "").await;
    let item = seed_media_item(
        &db.handle,
        &lib.id,
        &cache.path().join("copy.mp4").to_string_lossy(),
    )
    .await
    .id;
    let service = state.download_service.clone();
    let original = format!("/api/v1/items/{item}/download/original");
    let prepared = format!("/api/v1/downloads/{copy}/file");
    let app = crate::create_router(state, vec![]);
    let id = ItemId::new();
    let headers = [("x-mariner-download-attempt", id.as_str())];
    let mint = async |base: &str, session: &str| {
        redeem(
            &app,
            base,
            request(&app, "POST", &format!("{base}/ticket"), session, &headers).await,
        )
        .await
    };
    let a = mint(&original, &session).await;
    let b = mint(&original, &second).await;
    let c = mint(&prepared, &session).await;
    assert_eq!(service.idle_transfer_counts().await, (3, 1));
    assert_eq!(
        request(
            &app,
            "DELETE",
            &format!("{original}/ticket"),
            &session,
            &headers
        )
        .await
        .status(),
        204
    );
    assert_eq!(
        transfer(&app, &original, &a, "bytes=0-").await.status(),
        401
    );
    assert_eq!(
        transfer(&app, &original, &b, "bytes=0-").await.status(),
        206
    );
    assert_eq!(
        transfer(&app, &prepared, &c, "bytes=0-").await.status(),
        206
    );
}

#[tokio::test]
async fn socket_disconnect_then_restart_resumes_exact_original_bytes() {
    let (state, session, db) = authenticated_test_state().await;
    let (item, dir) = seed_item(&db, "interrupted").await;
    let original: Vec<u8> = (0..4_500_001).map(|i| (i % 251) as u8).collect();
    std::fs::write(dir.path().join("interrupted.mkv"), &original).unwrap();
    let base = format!("/api/v1/items/{item}/download/original");
    let app = crate::create_router(state, vec![]);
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
    let restarted = crate::create_router(
        crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle),
        vec![],
    );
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
    for (duplicate, expected) in [
        (("authorization", "Bearer duplicate"), 401),
        (("if-match", etag), 412),
        (("range", "bytes=3-"), 416),
        (("if-range", etag), 200),
    ] {
        let response = request(
            &app,
            "GET",
            &path,
            token,
            &[
                ("if-match", etag),
                ("if-range", etag),
                ("range", "bytes=1-"),
                duplicate,
            ],
        )
        .await;
        assert_eq!(response.status(), expected);
    }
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
    let pending = request(&app, "POST", &format!("{base}/ticket"), &session, &[]).await;
    assert_eq!(pending.status(), 202);
    let pending = body_json(pending).await;
    let poll = async || {
        request(
            &app,
            "GET",
            &format!("{base}/ticket/ready"),
            pending["token"].as_str().unwrap(),
            &[],
        )
        .await
    };
    state
        .user_service
        .revoke_library(viewer.clone(), lib.id.clone())
        .await
        .unwrap();
    assert_eq!(poll().await.status(), 404);
    state
        .user_service
        .grant_library(viewer.clone(), lib.id.clone())
        .await
        .unwrap();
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
    drop(app);
    let app = crate::create_router(
        crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle),
        vec![],
    );
    assert_eq!(
        transfer(&app, &base, &ticket, "bytes=0-").await.status(),
        401
    );
    let refresh = issue(&app, &base, &session).await;
    assert_eq!(refresh["etag"], ticket["etag"]);
    assert_ne!(refresh["token"], ticket["token"]);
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
        transfer(&app, &base, &refresh, "bytes=5-").await.status(),
        404
    );
    let missing = request(&app, "POST", &format!("{base}/ticket"), &session, &[]).await;
    assert_eq!(missing.status(), 404);
    assert_eq!(missing.headers()["x-mariner-download-tickets"], "1");
}

const BLOCK: usize = 1024 * 1024;

#[derive(Clone, Copy)]
enum DuringOpen {
    Logout,
    RevokeAccess,
    Healthy,
}

async fn stalled_open(periodic: bool, action: DuringOpen) {
    let db = mariner_core::test_support::test_db().await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("slow-open.mkv");
    std::fs::write(&path, vec![7; BLOCK + 1]).unwrap();
    let lib = seed_library(&db.handle, "private", LibraryType::Movie, "").await;
    let item = seed_media_item(&db.handle, &lib.id, &path.to_string_lossy()).await;
    let (state, session) = standard_user_state(&db, std::slice::from_ref(&lib.id), None).await;
    let user = state
        .auth_service
        .validate_session(&session)
        .await
        .unwrap()
        .user
        .id;
    let base = format!("/api/v1/items/{}/download/original", item.id);
    let app = crate::create_router(state.clone(), vec![]);
    let ticket = issue(&app, &base, &session).await;
    let delay = Duration::from_millis(5100);
    let mut body = if periodic {
        let response = transfer(&app, &base, &ticket, "bytes=0-").await;
        assert_eq!(response.status(), 206);
        let mut stream = response.into_body().into_data_stream();
        assert_eq!(stream.next().await.unwrap().unwrap().len(), BLOCK);
        tokio::time::sleep(delay).await;
        Some(stream)
    } else {
        None
    };
    let entered = state.download_service.pause_next_transfer_open().await;
    let stall = async {
        let release = entered.await.unwrap();
        match action {
            DuringOpen::Logout => state.auth_service.destroy_session(&session).await.unwrap(),
            DuringOpen::RevokeAccess => state
                .user_service
                .revoke_library(user, lib.id)
                .await
                .unwrap(),
            DuringOpen::Healthy => {}
        }
        tokio::time::sleep(delay).await;
        release.send(()).unwrap();
    };
    let fetch = async {
        if let Some(stream) = body.as_mut() {
            let result = stream.next().await.unwrap();
            if matches!(action, DuringOpen::Healthy) {
                assert_eq!(result.unwrap().as_ref(), &[7]);
            } else {
                assert!(result.is_err(), "released a block after access loss");
            }
        } else {
            let response = transfer(&app, &base, &ticket, "bytes=0-0").await;
            match action {
                DuringOpen::Logout => assert_eq!(response.status(), 401),
                DuringOpen::RevokeAccess => assert_eq!(response.status(), 404),
                DuringOpen::Healthy => {
                    assert_eq!(response.status(), 206);
                    assert_eq!(
                        to_bytes(response.into_body(), 1).await.unwrap().as_ref(),
                        &[7]
                    );
                }
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(20), async {
        tokio::join!(stall, fetch);
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn stalled_initial_open_rechecks_logout_before_delivery() {
    stalled_open(false, DuringOpen::Logout).await;
}

#[tokio::test]
async fn stalled_periodic_open_rechecks_logout_before_delivery() {
    stalled_open(true, DuringOpen::Logout).await;
}

#[tokio::test]
async fn stalled_opens_recheck_permissions_and_recover_healthy_readers() {
    tokio::join!(
        stalled_open(false, DuringOpen::RevokeAccess),
        stalled_open(true, DuringOpen::RevokeAccess),
        stalled_open(false, DuringOpen::Healthy),
        stalled_open(true, DuringOpen::Healthy),
    );
}

#[tokio::test]
async fn two_stale_snapshots_fail_closed_and_a_fresh_request_can_recover() {
    let (state, session, db) = authenticated_test_state().await;
    let (item, _dir) = seed_item(&db, "two-stalls").await;
    let base = format!("/api/v1/items/{item}/download/original");
    let app = crate::create_router(state.clone(), vec![]);
    let ticket = issue(&app, &base, &session).await;
    let first = state.download_service.pause_next_transfer_open().await;
    let stalls = async {
        let release = first.await.unwrap();
        let second = state.download_service.pause_next_transfer_open().await;
        tokio::time::sleep(Duration::from_millis(5100)).await;
        release.send(()).unwrap();
        let release = second.await.unwrap();
        tokio::time::sleep(Duration::from_millis(5100)).await;
        release.send(()).unwrap();
    };
    let (_, response) = tokio::time::timeout(Duration::from_secs(20), async {
        tokio::join!(stalls, transfer(&app, &base, &ticket, "bytes=0-"))
    })
    .await
    .unwrap();
    assert_eq!(response.status(), 500);
    let recovered = transfer(&app, &base, &ticket, "bytes=0-").await;
    assert_eq!(
        to_bytes(recovered.into_body(), 12).await.unwrap(),
        "source bytes"
    );
}

#[tokio::test]
async fn obsolete_generation_releases_owner_budget_without_revoking_other_resources() {
    let (mut state, session, db) = authenticated_test_state().await;
    state.download_service =
        state
            .download_service
            .with_transfer_test_limits(|| {}, Duration::from_secs(10), 8, 1);
    let other = seed_user(&db.handle, "other-admin", true).await;
    let other_session = state.auth_service.create_session(other.id).await.unwrap();
    let (item, dir) = seed_item(&db, "replace").await;
    let (separate, _other_dir) = seed_item(&db, "unchanged").await;
    let base = format!("/api/v1/items/{item}/download/original");
    let other_base = format!("/api/v1/items/{separate}/download/original");
    let app = crate::create_router(state, vec![]);
    let old = issue(&app, &base, &session).await;
    let unrelated = issue(&app, &other_base, &other_session).await;
    let replacement = dir.path().join("new");
    std::fs::write(&replacement, "replacement!").unwrap();
    std::fs::rename(replacement, dir.path().join("replace.mkv")).unwrap();
    // A replacement mint must work at quota without probing the old ticket first.
    let new = issue(&app, &base, &session).await;
    assert_eq!(transfer(&app, &base, &old, "bytes=0-").await.status(), 401);
    assert_ne!(old["etag"], new["etag"]);
    for (resource, ticket, expected) in [
        (&base, &new, "replacement!"),
        (&other_base, &unrelated, "source bytes"),
    ] {
        let response = transfer(&app, resource, ticket, "bytes=0-").await;
        assert_eq!(response.status(), 206);
        assert_eq!(to_bytes(response.into_body(), 12).await.unwrap(), expected);
    }
}

#[tokio::test]
async fn deleting_prepared_releases_quota_and_rejected_mints_do_no_indexing() {
    let (mut state, session, db) = authenticated_test_state().await;
    state.download_service =
        state
            .download_service
            .with_transfer_test_limits(|| {}, Duration::from_secs(10), 8, 1);
    let (item, _dir) = seed_item(&db, "quota").await;
    let owner = state
        .auth_service
        .validate_session(&session)
        .await
        .unwrap()
        .user
        .id;
    let (id, _copy) = seed_download(&db, owner.clone(), item.clone(), true).await;
    let second = state.auth_service.create_session(owner).await.unwrap();
    let app = crate::create_router(state.clone(), vec![]);
    let base = format!("/api/v1/downloads/{id}/file");
    let original = format!("/api/v1/items/{item}/download/original");
    let ticket = issue(&app, &base, &session).await;
    issue(&app, &base, &second).await;
    assert_eq!(
        request(&app, "POST", &format!("{original}/ticket"), &session, &[])
            .await
            .status(),
        429
    );
    assert_eq!(state.download_service.idle_transfer_counts().await, (2, 1));
    assert!(
        state
            .download_service
            .delete_download_admin(id)
            .await
            .unwrap()
    );
    assert_eq!(state.download_service.idle_transfer_counts().await.0, 0);
    assert_eq!(
        transfer(&app, &base, &ticket, "bytes=0-").await.status(),
        401
    );
    issue(&app, &original, &session).await;
}

#[tokio::test]
async fn revocation_interrupts_post_poll_open() {
    let (state, session, db) = authenticated_test_state().await;
    let (item, _dir) = seed_item(&db, "slow-ready").await;
    let app = crate::create_router(state.clone(), vec![]);
    let path = format!("/api/v1/items/{item}/download/original/ticket");
    let pending = body_json(request(&app, "POST", &path, &session, &[]).await).await;
    let gate = state.download_service.pause_next_transfer_open().await;
    let ready = format!("{path}/ready");
    let mut poll = Box::pin(request(
        &app,
        "GET",
        &ready,
        pending["token"].as_str().unwrap(),
        &[],
    ));
    let _hold = tokio::select! {
        gate = gate => gate.unwrap(),
        response = &mut poll => panic!("unexpected early response: {}",response.status()),
    };
    assert_eq!(
        request(&app, "DELETE", &path, &session, &[]).await.status(),
        204
    );
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(2), poll)
            .await
            .unwrap()
            .status(),
        401
    );
}

#[tokio::test]
async fn impossible_owner_size_never_starts_or_caches_a_scan() {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    let (mut state, session, db) = authenticated_test_state().await;
    let starts = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&starts);
    state.download_service = state.download_service.with_transfer_test_limits(
        move || {
            counter.fetch_add(1, Ordering::Relaxed);
        },
        Duration::from_secs(10),
        1,
        1,
    );
    let (item, dir) = seed_item(&db, "oversize").await;
    let path = dir.path().join("oversize.mkv");
    std::fs::write(&path, vec![1; BLOCK + 1]).unwrap();
    let base = format!("/api/v1/items/{item}/download/original");
    let app = crate::create_router(state.clone(), vec![]);
    let response = request(&app, "POST", &format!("{base}/ticket"), &session, &[]).await;
    assert_eq!(response.status(), 413);
    assert_eq!(body_json(response).await["code"], "payload_too_large");
    assert_eq!(state.download_service.idle_transfer_counts().await, (0, 0));
    assert_eq!(starts.load(Ordering::Relaxed), 0);
    std::fs::write(path, vec![1; BLOCK]).unwrap();
    issue(&app, &base, &session).await;
    assert_eq!(starts.load(Ordering::Relaxed), 1);
}

#[tokio::test]
async fn cold_slots_are_first_come_under_sustained_single_owner_load() {
    let (mut state, session, db) = authenticated_test_state().await;
    let other = seed_user(&db.handle, "other-admin", true).await;
    let other_session = state.auth_service.create_session(other.id).await.unwrap();
    let (release, rx) = std::sync::mpsc::channel::<()>();
    let rx = std::sync::Mutex::new(rx);
    state.download_service = state.download_service.with_transfer_test_limits(
        move || {
            let _ = rx.lock().unwrap().recv_timeout(Duration::from_secs(10));
        },
        Duration::from_secs(10),
        8,
        8,
    );
    let app = crate::create_router(state.clone(), vec![]);
    let mut dirs = Vec::new();
    for name in ["load-a", "load-b"] {
        let (item, dir) = seed_item(&db, name).await;
        dirs.push(dir);
        let path = format!("/api/v1/items/{item}/download/original/ticket");
        assert_eq!(
            request(&app, "POST", &path, &session, &[]).await.status(),
            202
        );
    }
    let (item, _dir) = seed_item(&db, "contender").await;
    let path = format!("/api/v1/items/{item}/download/original/ticket");
    let start = Instant::now();
    for _ in 0..20 {
        let busy = request(&app, "POST", &path, &other_session, &[]).await;
        assert_eq!(busy.status(), 429);
        assert_eq!(busy.headers()["retry-after"], "2");
        assert_eq!(busy.headers()["cache-control"], "private, no-store");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let held = start.elapsed();
    drop(release);
    state.download_service.idle_transfer_counts().await;
    assert_eq!(
        request(&app, "POST", &path, &other_session, &[])
            .await
            .status(),
        202
    );
    eprintln!(
        "second owner: 0/20 admitted over {held:?}; admitted {:?} after release",
        start.elapsed() - held
    );
}

#[tokio::test]
async fn cold_scan_reclaims_logged_out_parent_without_another_request() {
    let (mut state, session, db) = authenticated_test_state().await;
    let (release, rx) = std::sync::mpsc::channel::<()>();
    let rx = std::sync::Mutex::new(rx);
    let (started, mut wait) = tokio::sync::mpsc::channel(1);
    state.download_service = state.download_service.with_transfer_test_limits(
        move || {
            started.blocking_send(()).unwrap();
            rx.lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(15))
                .unwrap();
        },
        Duration::from_secs(10),
        8,
        8,
    );
    let (item, _dir) = seed_item(&db, "orphan").await;
    let path = format!("/api/v1/items/{item}/download/original/ticket");
    let app = crate::create_router(state.clone(), vec![]);
    assert_eq!(
        request(&app, "POST", &path, &session, &[]).await.status(),
        202
    );
    wait.recv().await.unwrap();
    state.auth_service.destroy_session(&session).await.unwrap();
    tokio::time::sleep(Duration::from_secs(5)).await;
    release.send(()).unwrap();
    assert_eq!(state.download_service.idle_transfer_counts().await, (0, 0));
}

#[tokio::test]
async fn invalidation_then_admission_and_delete_stop_a_sibling_reader_before_live_recheck() {
    let (state, session, db) = authenticated_test_state().await;
    let (item, dir) = seed_item(&db, "shared").await;
    let path = dir.path().join("shared.mkv");
    let mut bytes = vec![3; BLOCK * 3];
    std::fs::write(&path, &bytes).unwrap();
    let base = format!("/api/v1/items/{item}/download/original");
    let app = crate::create_router(state, vec![]);
    let ticket = issue(&app, &base, &session).await;
    let start = Instant::now();
    let mut sibling = transfer(&app, &base, &ticket, "bytes=0-")
        .await
        .into_body()
        .into_data_stream();
    let mut detector = transfer(&app, &base, &ticket, "bytes=1048576-")
        .await
        .into_body()
        .into_data_stream();
    for body in [&mut sibling, &mut detector] {
        assert_eq!(body.next().await.unwrap().unwrap().len(), BLOCK);
    }
    bytes[2 * BLOCK] ^= 1;
    std::fs::write(path, bytes).unwrap();
    assert!(detector.next().await.unwrap().is_err());
    let mint = format!("{base}/ticket");
    assert_eq!(
        request(&app, "POST", &mint, &session, &[]).await.status(),
        202
    );
    assert_eq!(
        request(&app, "DELETE", &mint, &session, &[]).await.status(),
        204
    );
    assert!(sibling.next().await.unwrap().is_err());
    assert!(start.elapsed() < Duration::from_secs(5));
}

#[tokio::test]
async fn revocation_stops_both_open_bodies_and_rewrite_stops_at_the_first_bad_block() {
    let (mut state, session, db) = authenticated_test_state().await;
    state.download_service =
        state
            .download_service
            .with_transfer_test_limits(|| {}, Duration::from_secs(10), 8, 8);
    let owner = state
        .auth_service
        .validate_session(&session)
        .await
        .unwrap()
        .user
        .id;
    let (item, dir) = seed_item(&db, "live").await;
    let (id, copy_dir) = seed_download(&db, owner, item.clone(), false).await;
    let source = dir.path().join("live.mkv");
    let copy = copy_dir.path().join("copy.mp4");
    let payload = vec![3; BLOCK + 100];
    std::fs::write(&source, &payload).unwrap();
    std::fs::write(&copy, &payload).unwrap();
    download_repo::mark_ready(
        &db.handle,
        &id,
        &copy.to_string_lossy(),
        payload.len() as i64,
        now_secs(),
        now_secs() + 3600,
    )
    .await
    .unwrap();
    let original = format!("/api/v1/items/{item}/download/original");
    let prepared = format!("/api/v1/downloads/{id}/file");
    let app = crate::create_router(state.clone(), vec![]);
    for base in [&original, &prepared] {
        let ticket = issue(&app, base, &session).await;
        let mut body = transfer(&app, base, &ticket, "bytes=0-")
            .await
            .into_body()
            .into_data_stream();
        assert_eq!(body.next().await.unwrap().unwrap().len(), BLOCK);
        assert_eq!(
            request(&app, "DELETE", &format!("{base}/ticket"), &session, &[])
                .await
                .status(),
            204
        );
        assert!(body.next().await.unwrap().is_err());
    }
    let ticket = issue(&app, &original, &session).await;
    let mut body = transfer(&app, &original, &ticket, "bytes=0-")
        .await
        .into_body()
        .into_data_stream();
    assert_eq!(body.next().await.unwrap().unwrap().len(), BLOCK);
    let mut changed = payload;
    changed[BLOCK] ^= 1;
    std::fs::write(source, changed).unwrap();
    assert!(body.next().await.unwrap().is_err());

    let ticket = issue(&app, &prepared, &session).await;
    let mut body = transfer(&app, &prepared, &ticket, "bytes=0-")
        .await
        .into_body()
        .into_data_stream();
    assert_eq!(body.next().await.unwrap().unwrap().len(), BLOCK);
    state.auth_service.destroy_session(&session).await.unwrap();
    assert!(body.next().await.unwrap().is_err());
}

#[tokio::test]
async fn last_reservation_redeems_repeatedly_and_logout_releases_owner_quota() {
    let (mut state, session, db) = authenticated_test_state().await;
    state.download_service =
        state
            .download_service
            .with_transfer_test_limits(|| {}, Duration::from_secs(10), 1, 1);
    let owner = state
        .auth_service
        .validate_session(&session)
        .await
        .unwrap()
        .user
        .id;
    let other = seed_user(&db.handle, "second-admin", true).await;
    let other_session = state.auth_service.create_session(other.id).await.unwrap();
    let (item, _dir) = seed_item(&db, "last").await;
    let (second, _second_dir) = seed_item(&db, "other").await;
    let path = format!("/api/v1/items/{item}/download/original/ticket");
    let second_base = format!("/api/v1/items/{second}/download/original");
    let app = crate::create_router(state.clone(), vec![]);
    let pending = request(&app, "POST", &path, &session, &[]).await;
    assert_eq!(pending.status(), 202);
    let pending = body_json(pending).await;
    let ready = format!("{path}/ready");
    let bearer = pending["token"].as_str().unwrap();
    let lost = request(&app, "GET", &ready, bearer, &[]).await;
    assert_eq!(lost.status(), 200);
    let replay = request(&app, "GET", &ready, bearer, &[]).await;
    assert_eq!(replay.status(), 200);
    assert_eq!(body_json(lost).await, body_json(replay).await);
    assert_eq!(
        request(&app, "POST", &path, &session, &[]).await.status(),
        429
    );
    issue(&app, &second_base, &other_session).await;
    state.auth_service.destroy_session(&session).await.unwrap();
    let replacement = state.auth_service.create_session(owner).await.unwrap();
    issue(&app, &second_base, &replacement).await;
    assert_eq!(
        request(&app, "GET", &ready, bearer, &[]).await.status(),
        401
    );
}

#[tokio::test]
async fn poll_retries_then_observes_shutdown_and_session_loss_while_waiting() {
    for shutdown in [true, false] {
        let (mut state, session, db) = authenticated_test_state().await;
        let (item, _dir) = seed_item(&db, "slow").await;
        let (release, rx) = std::sync::mpsc::channel::<()>();
        let rx = std::sync::Mutex::new(rx);
        state.download_service = state.download_service.with_transfer_test_limits(
            move || {
                let _ = rx.lock().unwrap().recv_timeout(Duration::from_secs(10));
            },
            Duration::from_millis(100),
            4,
            4,
        );
        let app = crate::create_router(state.clone(), vec![]);
        let path = format!("/api/v1/items/{item}/download/original/ticket");
        let pending = body_json(request(&app, "POST", &path, &session, &[]).await).await;
        let ready = format!("{path}/ready");
        let token = pending["token"].as_str().unwrap();
        let retry = request(&app, "GET", &ready, token, &[]).await;
        assert_eq!(retry.status(), 202);
        assert_eq!(retry.headers()["retry-after"], "2");
        assert_eq!(body_json(retry).await, pending);
        let mut waiting = Box::pin(request(&app, "GET", &ready, token, &[]));
        assert!(futures::poll!(&mut waiting).is_pending());
        if shutdown {
            state.shutdown.cancel();
            assert_eq!(waiting.await.status(), 503);
        } else {
            state.auth_service.destroy_session(&session).await.unwrap();
            release.send(()).unwrap();
            assert_eq!(waiting.await.status(), 401);
        }
    }
}

#[tokio::test(flavor = "current_thread")]
async fn independent_blocking_downloads_leave_the_runtime_responsive() {
    let (mut state, session, db) = authenticated_test_state().await;
    let delay = Duration::from_millis(180);
    state.download_service = state.download_service.with_transfer_test_limits(
        move || std::thread::sleep(delay),
        Duration::from_secs(5),
        8,
        8,
    );
    let (a, _a_dir) = seed_item(&db, "first").await;
    let (b, _b_dir) = seed_item(&db, "second").await;
    let app = crate::create_router(state, vec![]);
    let first = format!("/api/v1/items/{a}/download/original");
    let second = format!("/api/v1/items/{b}/download/original");
    let (one, two) = tokio::join!(
        issue(&app, &first, &session),
        issue(&app, &second, &session)
    );
    let read = async |base: &str, ticket: &Value| {
        let response = transfer(&app, base, ticket, "bytes=0-").await;
        assert_eq!(
            to_bytes(response.into_body(), 12).await.unwrap(),
            "source bytes"
        );
    };
    let start = Instant::now();
    read(&first, &one).await;
    read(&second, &two).await;
    let sequential = start.elapsed();
    let start = Instant::now();
    let instant = async {
        let res = request(&app, "GET", "/api/v1/downloads", &session, &[]).await;
        assert_eq!(res.status(), 200);
        start.elapsed()
    };
    let (_, _, elapsed) = tokio::join!(read(&first, &one), read(&second, &two), instant);
    assert!(elapsed < delay, "instant request took {elapsed:?}");
    assert!(
        start.elapsed() < sequential,
        "sequential baseline {sequential:?}"
    );
}
