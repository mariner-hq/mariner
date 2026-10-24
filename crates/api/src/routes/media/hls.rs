//! HLS adaptive-bitrate streaming endpoints.
//!
//! Two endpoints:
//! - `GET /api/v1/items/:id/hls` — initiate an HLS session, returns the
//!   master playlist URL.
//! - `GET /api/v1/hls/:session_id/*path` — serve `.m3u8` playlists and
//!   `.ts` segment files from the HLS cache.

use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{header, StatusCode};
use axum::response::Response;
use axum::Router;
use mariner_core::events::EventBus;
use mariner_core::parental::ContentRestriction;
use mariner_core::services::{
    HlsService, HlsSessionOptions, PlaybackRequest, PlaybackService, StreamService,
};
use mariner_core::ItemId;
use serde::Deserialize;
use std::path::PathBuf;
use tokio_util::io::ReaderStream;

use crate::error::ApiError;
use crate::middleware::AuthUser;
use crate::routes::dto::HlsSessionResponse;

/// Register HLS routes under `/api/v1`.
pub fn router() -> Router<crate::AppState> {
    Router::new()
        .route(
            "/api/v1/items/:id/hls",
            axum::routing::get(start_hls_session),
        )
        .route(
            "/api/v1/hls/:session_id",
            axum::routing::delete(end_hls_session),
        )
        .route(
            "/api/v1/hls/:session_id/*path",
            axum::routing::get(serve_hls_file).head(serve_hls_file),
        )
}

/// Query parameters for starting an HLS session. Shared by the authenticated
/// and guest start routes.
#[derive(Debug, Deserialize)]
pub(crate) struct HlsStartQuery {
    /// Where in the source the transcode should begin, in seconds. Omitted /
    /// 0 = from the start. The player sends the resume position (or a far-seek
    /// target) so the playlist window starts there.
    #[serde(default)]
    pub(crate) start_seconds: Option<f64>,
    /// The client's per-tab/device identity (opaque). A new session from the
    /// SAME client replaces that client's previous session — quick back/forward
    /// navigation re-opens the same tab — while sessions from other tabs or
    /// devices are left running (they hold their own transcode slots).
    #[serde(default)]
    pub(crate) client_session_id: Option<String>,
}

/// Start an HLS adaptive-bitrate transcoding session for a media item.
///
/// Returns JSON with the session ID and master playlist URL. The ffmpeg
/// process runs in the background — the client should poll the master
/// playlist endpoint until it returns 200.
#[utoipa::path(
    get,
    path = "/api/v1/items/{id}/hls",
    params(
        ("id" = String, Path, description = "Media item ID"),
        ("start_seconds" = Option<f64>, Query, description = "Where in the source the transcode begins, in seconds (resume/far-seek). Omitted or 0 = from the start."),
        ("client_session_id" = Option<String>, Query, description = "The client's per-tab/device identity: a new session from the same client replaces its previous session; other clients' sessions are left running.")
    ),
    responses(
        (status = 200, description = "HLS session created", body = HlsSessionResponse),
        (status = 401, description = "Authentication required"),
        (status = 404, description = "Item not found or file missing"),
        (status = 422, description = "Item not viewable or source too low-res for any tier"),
        (status = 500, description = "Internal server error")
    ),
    tag = "streaming"
)]
async fn start_hls_session(
    State(hls): State<HlsService>,
    State(stream): State<StreamService>,
    State(playback): State<PlaybackService>,
    State(events): State<EventBus>,
    auth: AuthUser,
    Path(id): Path<String>,
    Query(query): Query<HlsStartQuery>,
) -> Result<Response, ApiError> {
    let item_id = ItemId::parse_str(&id)?;

    // A negative or non-finite start position is a client error — never let
    // it reach ffmpeg's `-ss` (the service clamps the valid range further).
    let start_seconds = match query.start_seconds {
        Some(s) if s.is_finite() && s >= 0.0 => s,
        Some(_) => {
            return Err(ApiError::UnprocessableEntity(
                "start_seconds must be a non-negative number".into(),
            ))
        }
        None => 0.0,
    };

    // The client identity is opaque, but the registry holds it in memory for
    // the session's life — cap it at the trust boundary so an unbounded
    // string can't be stored per live session.
    if query
        .client_session_id
        .as_ref()
        .is_some_and(|id| id.len() > 128)
    {
        return Err(ApiError::UnprocessableEntity(
            "client_session_id must be at most 128 characters".into(),
        ));
    }

    let restriction = ContentRestriction::for_session(
        auth.is_admin(),
        auth.profile.max_content_rating.as_deref(),
        auth.pin_override_active,
    );

    // The use case (resolve → clamp → transcode → playback row → event,
    // with slot compensation) lives in the service.
    let started = hls
        .start_playback_session(
            &stream,
            &playback,
            &events,
            PlaybackRequest {
                item_id,
                user_id: auth.id(),
                is_admin: auth.is_admin(),
                restriction: restriction.clone(),
            },
            HlsSessionOptions {
                start_seconds,
                client_id: query.client_session_id,
                party_id: None,
                per_user_permit_key: None,
            },
        )
        .await?;

    let body = HlsSessionResponse::from_info(
        &started.info,
        started.duration_seconds,
        started.start_seconds,
        "/api/v1",
    );
    let json = match serde_json::to_vec(&body) {
        Ok(json) => json,
        Err(e) => {
            // Same slot-hygiene as the playback-row failure: a serialization
            // failure must not hold the transcode slot for the whole idle
            // timeout while the client never learns its id.
            let _ = hls
                .end_session(&started.info.session_id, &auth.id(), auth.is_admin())
                .await;
            return Err(ApiError::Internal(format!(
                "failed to serialize response: {e}"
            )));
        }
    };
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(json))
        .map_err(|e| ApiError::Internal(format!("failed to build response: {e}")))
}

/// End a live HLS session: stop its transcode, remove its session dir, and
/// release the single transcode slot. The player calls this when it is left
/// (unmount, refresh, tab close) so an abandoned transcode can't block the
/// next playback attempt; only the session's owner (or an admin) can end it.
#[utoipa::path(
    delete,
    path = "/api/v1/hls/{session_id}",
    params(
        ("session_id" = String, Path, description = "HLS session ID")
    ),
    responses(
        (status = 204, description = "Session ended"),
        (status = 401, description = "Authentication required"),
        (status = 404, description = "Session not found or not owned by the caller", body = crate::error::ErrorBody),
        (status = 500, description = "Internal server error", body = crate::error::ErrorBody)
    ),
    tag = "streaming"
)]
pub async fn end_hls_session(
    State(hls): State<HlsService>,
    auth: AuthUser,
    Path(session_id): Path<String>,
) -> Result<StatusCode, ApiError> {
    // Party-owned sessions are the room's, not the starter's: ending one
    // requires CURRENT membership (gauntlet M2) — a member who left must
    // not be able to kill the shared session out from under the watchers.
    // Solo sessions fall through to `end_session`'s owner-only rule.
    if !hls
        .can_end_session(&session_id, &auth.id(), auth.is_admin())
        .await
    {
        return Err(ApiError::NotFound("session not found".into()));
    }
    hls.end_session(&session_id, &auth.id(), auth.is_admin())
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Serve an HLS playlist or segment file from the cache directory.
///
/// Path is resolved as `{cache_dir}/{session_id}/{*path}`.
/// Returns appropriate MIME types for `.m3u8` and `.ts` files.
#[utoipa::path(
    get,
    path = "/api/v1/hls/{session_id}/{path}",
    params(
        ("session_id" = String, Path, description = "HLS session ID"),
        ("path" = String, Path, description = "Path to playlist or segment within session dir (may include subdirectories, e.g. `1080p/segment_000.ts`)")
    ),
    responses(
        (status = 200, description = "HLS file served (M3U8 or TS)"),
        (status = 401, description = "Authentication required"),
        (status = 404, description = "File not found (session may have expired)"),
        (status = 500, description = "Internal server error")
    ),
    tag = "streaming"
)]
async fn serve_hls_file(
    State(hls): State<HlsService>,
    State(stream): State<StreamService>,
    auth: AuthUser,
    Path((session_id, file_path)): Path<(String, String)>,
) -> Result<Response, ApiError> {
    // Bind the session to its owner: a valid cookie plus a well-formed UUID
    // must not bypass the library grants and content restriction that were
    // checked at session start (the UUID alone is not a bearer credential —
    // defense in depth). This runs BEFORE the dir touch, so a foreign request
    // can't keep a session's idle watchdog from firing by bumping its mtime
    // (transcode-slot pinning).
    if !hls
        .session_owner(&stream.pool(), &session_id, &auth.id(), auth.is_admin())
        .await
    {
        return Err(hls_file_not_found());
    }

    serve_hls_session_file(&hls, &session_id, &file_path).await
}

/// The 404 body for a missing/foreign/expired HLS file — identical for every
/// reason so the response never confirms whether a session exists.
pub(crate) fn hls_file_not_found() -> ApiError {
    ApiError::NotFound("HLS file not found (session may not be ready or has expired)".into())
}

/// Serve a file from an ALREADY-AUTHORIZED HLS session: resolve the session
/// dir, guard traversal, touch the idle watchdog, advance the pause clock for
/// segments, and stream the bytes. The caller owns the authorization verdict
/// (owner / party member / guest token binding).
pub(crate) async fn serve_hls_session_file(
    hls: &HlsService,
    session_id: &str,
    file_path: &str,
) -> Result<Response, ApiError> {
    let session_dir = match hls.session_dir(session_id) {
        Some(dir) => dir,
        // Not a well-formed UUID — never join the raw segment into the cache
        // path (a `..` session id would escape the cache dir). 404 keeps the
        // session-id format private, same as an expired session.
        None => return Err(hls_file_not_found()),
    };

    // Prevent path traversal: the resolved path must stay within the session dir.
    let resolved = normalize_hls_path(&session_dir, file_path).await?;

    // Touch the session directory to update its mtime (keeps the session alive).
    if let Err(e) = mariner_core::touch_session_dir(&session_dir).await {
        tracing::warn!(
            session_id = %session_id,
            error = %e,
            "failed to touch HLS session dir; session may expire prematurely"
        );
    }

    // Fix A (pause watchdog): only `.ts` segment requests advance the pause
    // clock and resume a suspended transcode — playlist polls don't count (a
    // paused hls.js client polls the playlist, and must not defeat the pause).
    if file_path.ends_with(".ts") {
        hls.note_segment_request(session_id).await;
    }

    match tokio::fs::File::open(&resolved).await {
        Ok(file) => {
            let metadata = file
                .metadata()
                .await
                .map_err(|e| ApiError::Internal(format!("failed to stat HLS file: {e}")))?;

            let content_type = mime_for_path(file_path);
            let file_size = metadata.len();

            // 64 KiB chunks — the same buffer size serve.rs uses for
            // direct-play. The tokio-util default (8 KiB) means a 2-4 MB
            // segment costs 250-500 read syscalls.
            let body = Body::from_stream(ReaderStream::with_capacity(file, 64 * 1024));

            let mut response = Response::builder()
                .status(StatusCode::OK)
                .header(header::CONTENT_TYPE, content_type)
                .header(header::CONTENT_LENGTH, file_size.to_string());

            // Playlists should not be cached (they update as segments are written).
            // Segments can be cached briefly.
            if file_path.ends_with(".m3u8") {
                response = response.header(header::CACHE_CONTROL, "no-cache");
            } else {
                response = response.header(header::CACHE_CONTROL, "max-age=300");
            }

            Ok(response
                .body(body)
                .map_err(|e| ApiError::Internal(format!("failed to build response: {e}")))?)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(hls_file_not_found()),
        Err(e) => Err(ApiError::Internal(format!("failed to open HLS file: {e}"))),
    }
}

/// Resolve an MIME type for an HLS file path.
fn mime_for_path(path: &str) -> &'static str {
    if path.ends_with(".m3u8") {
        "application/vnd.apple.mpegurl"
    } else if path.ends_with(".ts") {
        "video/mp2t"
    } else if path.ends_with(".m4s") {
        // Forward-looking: fMP4 segments not yet produced (ffmpeg uses
        // `-hls_segment_type mpegts` for.ts in v1). This arm exists so
        // the code is ready when fMP4 is enabled.
        "video/iso.segment"
    } else {
        "application/octet-stream"
    }
}

/// Resolve and validate an HLS file path, preventing directory traversal.
///
/// The resolved path must be a descendant of `session_dir`. Runs on the async
/// filesystem API so the hot serving path never blocks the runtime on
/// `std::fs`; the traversal guard itself is unchanged.
async fn normalize_hls_path(
    session_dir: &std::path::Path,
    file_path: &str,
) -> Result<PathBuf, ApiError> {
    // Strip leading '/' if present (axum's wildcard captures it).
    let relative = file_path.strip_prefix('/').unwrap_or(file_path);

    // Reject only actual parent-dir traversal — a `..` path component — not
    // every segment name that happens to contain the substring (e.g. a
    // legitimate `foo..bar.ts`).
    if std::path::Path::new(relative)
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return Err(ApiError::BadRequest("invalid HLS file path".into()));
    }

    let resolved = session_dir.join(relative);

    // One canonicalize on the resolved path suffices: `HlsService` canonical-
    // izes the cache dir at construction, so the session base is already
    // canonical (no per-request realpath on the base — it can be slow on
    // network filesystems). Symlinks inside the session dir are still resolved
    // and the canonical result is checked against the canonical base.
    match tokio::fs::canonicalize(&resolved).await {
        Ok(canon) => {
            if !canon.starts_with(session_dir) {
                return Err(ApiError::BadRequest("path traversal detected".into()));
            }
            Ok(canon)
        }
        Err(_) => {
            // Cannot canonicalize (e.g. directory doesn't exist yet for a
            // still-running transcode). Fall back to a simple prefix check
            // on the non-canonicalized path.
            if !resolved.starts_with(session_dir) {
                return Err(ApiError::BadRequest("path traversal detected".into()));
            }
            Ok(resolved)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mime_for_m3u8() {
        assert_eq!(
            mime_for_path("master.m3u8"),
            "application/vnd.apple.mpegurl"
        );
    }

    #[test]
    fn mime_for_ts() {
        assert_eq!(mime_for_path("1080p/segment_000.ts"), "video/mp2t");
    }

    #[test]
    fn mime_for_unknown() {
        assert_eq!(mime_for_path("something.xyz"), "application/octet-stream");
    }

    #[tokio::test]
    async fn normalize_rejects_traversal() {
        let dir = std::path::Path::new("/tmp/hls/abc123");
        let result = normalize_hls_path(dir, "../other/file.m3u8").await;
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn normalize_allows_valid_path() {
        let dir = std::path::Path::new("/tmp/hls/abc123");
        let result = normalize_hls_path(dir, "master.m3u8").await;
        assert!(result.is_ok());
    }

    /// A symlink inside the session dir that resolves OUTSIDE it must be
    /// rejected by the canonicalize + containment guard. The `..`-component
    /// check does not catch this (`escape.m3u8` has no `ParentDir` component),
    /// so only the `canonicalize` + `starts_with(session_dir)` check stops it.
    #[cfg(unix)]
    #[tokio::test]
    async fn normalize_rejects_symlink_escaping_the_session_dir() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let outside = tmp.path().join("outside");
        tokio::fs::create_dir_all(&outside).await.unwrap();
        let secret = outside.join("secret.m3u8");
        tokio::fs::write(&secret, b"#EXTM3U").await.unwrap();

        let session = tmp.path().join("session");
        tokio::fs::create_dir_all(&session).await.unwrap();
        // Mirror production: HlsService canonicalizes the cache dir at
        // construction, so the base handed to the guard is already canonical.
        let session = session.canonicalize().expect("canonical session");

        std::os::unix::fs::symlink(&secret, session.join("escape.m3u8")).expect("create symlink");

        let result = normalize_hls_path(&session, "escape.m3u8").await;
        assert!(
            matches!(result, Err(ApiError::BadRequest(_))),
            "a symlink escaping the session dir must be rejected, got {result:?}"
        );
    }

    #[tokio::test]
    async fn non_uuid_session_id_returns_404_without_touching_the_fs() {
        // Regression: a `..` (or any non-UUID) session_id segment must be
        // rejected before it is joined into the cache path — an attacker
        // could otherwise read arbitrary files via the traversal guard's
        // own parent-join (C1).
        use crate::test_helpers::authenticated_test_state;
        use axum::body::Body;
        use axum::http::{Request, StatusCode};
        use http_body_util::BodyExt;
        use tower::util::ServiceExt;

        let (state, token, _db) = authenticated_test_state().await;
        let app = router().with_state(state);

        for uri in [
            // Percent-encoded `..` survives proxy normalization and decodes
            // in axum's Path extractor — must 404, never resolve to a file.
            "/api/v1/hls/%2e%2e/mariner.db",
            "/api/v1/hls/%2e%2e/%2e%2e/etc/passwd",
            "/api/v1/hls/not-a-uuid/master.m3u8",
            "/api/v1/hls//master.m3u8",
        ] {
            let res = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(uri)
                        .header("cookie", format!("mariner_session={token}"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(
                res.status(),
                StatusCode::NOT_FOUND,
                "expected 404 for {uri}"
            );
            let bytes = res.into_body().collect().await.unwrap().to_bytes();
            let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(body["code"], "not_found");
        }
    }

    #[tokio::test]
    async fn valid_session_id_with_missing_file_returns_404() {
        use crate::test_helpers::authenticated_test_state;
        use axum::body::Body;
        use axum::http::{Request, StatusCode};
        use tower::util::ServiceExt;

        let (state, token, _db) = authenticated_test_state().await;
        let app = router().with_state(state);
        // Any well-formed UUID parses — session ids are v4, but the validator
        // accepts any version; ItemId::new is a convenient v7 uuid string.
        let session = mariner_core::ItemId::new().to_string();

        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/hls/{session}/master.m3u8"))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
    }

    /// Seed a probe-able media item plus an HLS service with its own cache
    /// dir, returning the router, the session cookie, the item id, the cache
    /// dir (for asserting dir removal), and the tempdir guard that keeps both
    /// the input file and the cache alive for the test's duration. Returns
    /// `None` (skip) when ffmpeg is unavailable.
    async fn hls_test_env(
        nvenc: bool,
        input_seconds: u64,
    ) -> Option<(
        axum::Router<()>,
        String,
        String,
        std::path::PathBuf,
        tempfile::TempDir,
        mariner_core::test_support::TestDb,
    )> {
        use mariner_core::models::technical_info::store_probe_result;
        use mariner_core::services::HlsService;
        use mariner_core::test_support;
        use mariner_core::LibraryType;
        use mariner_core::ProbedTechnicalInfo;

        let has_ffmpeg = tokio::process::Command::new("ffmpeg")
            .arg("-version")
            .output()
            .await
            .map(|o| o.status.success())
            .unwrap_or(false);
        if !has_ffmpeg {
            eprintln!("skipping hls test: ffmpeg not found");
            return None;
        }

        let db = test_support::test_db().await;
        let tmp = tempfile::tempdir().expect("tempdir");

        // A real 1280x720 h264+aac file for ffmpeg to transcode (720p source
        // → two active tiers, exercising the per-variant audio mapping). The
        // end-session test passes 60s so the transcode is still running when
        // it deletes a *live* session; other tests keep it short to stay
        // light under parallel load. Ultrafast keeps the input generation
        // itself fast (source quality is irrelevant here).
        let input = tmp.path().join("input.mp4");
        let gen = tokio::process::Command::new("ffmpeg")
            .args([
                "-y",
                "-f",
                "lavfi",
                "-i",
                &format!("testsrc=duration={input_seconds}:size=1280x720:rate=30"),
                "-f",
                "lavfi",
                "-i",
                &format!("sine=frequency=440:duration={input_seconds}"),
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-c:a",
                "aac",
                "-t",
                &input_seconds.to_string(),
            ])
            .arg(&input)
            .status()
            .await
            .expect("failed to spawn ffmpeg for test input");
        if !gen.success() {
            eprintln!("skipping hls test: failed to generate test input");
            return None;
        }

        let lib = test_support::seed_library(&db.handle, "hls-lib", LibraryType::Movie, "").await;
        let item = test_support::seed_media_item_with(
            &db.handle,
            &lib.id,
            &input.to_string_lossy(),
            test_support::SeedMediaItemOptions {
                size: 1,
                mtime: 1,
                created_at: 1,
                updated_at: 1,
                ..Default::default()
            },
        )
        .await;

        let probe = ProbedTechnicalInfo {
            container: Some("mov,mp4".into()),
            video_codec: Some("h264".into()),
            audio_codec: Some("aac".into()),
            resolution_width: Some(1280),
            resolution_height: Some(720),
            duration_seconds: Some(2.0),
            ..ProbedTechnicalInfo::default()
        };
        store_probe_result(&db.pool, &db.handle, item.id.clone(), &probe)
            .await
            .expect("store probe");

        let cache = tmp.path().join("hls-cache");
        let hls_service = HlsService::new(cache.clone(), 3600, 1, 1);
        let hls_service = if nvenc {
            hls_service.with_nvenc()
        } else {
            hls_service
        };
        let state = crate::AppState::new(db.pool.clone(), None)
            .with_hls(hls_service)
            .with_write_actor_all(&db.handle);
        let user = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .expect("register admin");
        let token = state
            .auth_service
            .create_session(user.id)
            .await
            .expect("create session");
        let app = crate::create_router(state, Vec::new());
        Some((app, token, item.id.to_string(), cache, tmp, db))
    }

    /// The full playback path: a session whose hardware encoder fails at
    /// startup must fall back to software and still produce a playable
    /// master playlist. Reproduces the broken-NVENC-in-a-container failure:
    /// the HLS service claims `h264_nvenc`, ffmpeg exits 1 before writing
    /// anything, and the session must self-heal instead of 404ing forever.
    #[tokio::test]
    async fn hls_falls_back_to_software_when_hardware_encoder_fails_at_startup() {
        use axum::body::Body;
        use axum::http::{Request, StatusCode};
        use http_body_util::BodyExt;
        use tower::util::ServiceExt;

        let Some((app, token, item_id, _cache, _tmp, _db)) = hls_test_env(true, 2).await else {
            return;
        };

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/items/{item_id}/hls"))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK, "session must be created");
        let body: serde_json::Value =
            serde_json::from_slice(&res.into_body().collect().await.unwrap().to_bytes()).unwrap();
        let session_id = body["session_id"].as_str().expect("session id");
        let master_url = format!("/api/v1/hls/{session_id}/master.m3u8");
        let deadline = tokio::time::Instant::now() + tokio::time::Duration::from_secs(20);
        loop {
            let poll = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(&master_url)
                        .header("cookie", format!("mariner_session={token}"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            if poll.status() == StatusCode::OK {
                break;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "master.m3u8 never appeared — the session did not recover"
            );
            tokio::time::sleep(tokio::time::Duration::from_millis(250)).await;
        }
    }

    /// Leaving a stream must not leave a zombie transcode behind: ending the
    /// session kills the ffmpeg process, removes the session dir, and frees
    /// the single transcode slot so the next playback attempt starts
    /// immediately instead of 503ing with `Busy`.
    #[tokio::test]
    async fn ending_a_session_frees_the_transcode_slot() {
        use axum::body::Body;
        use axum::http::{Request, StatusCode};
        use http_body_util::BodyExt;
        use tower::util::ServiceExt;

        let Some((app, token, item_id, cache_dir, _tmp, _db)) = hls_test_env(false, 60).await
        else {
            return;
        };

        // 1. Start a session and wait for it to be live.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/items/{item_id}/hls"))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK, "session must be created");
        let body: serde_json::Value =
            serde_json::from_slice(&res.into_body().collect().await.unwrap().to_bytes()).unwrap();
        let session_id = body["session_id"].as_str().expect("session id").to_string();
        let master_url = format!("/api/v1/hls/{session_id}/master.m3u8");

        let deadline = tokio::time::Instant::now() + tokio::time::Duration::from_secs(20);
        loop {
            let poll = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(&master_url)
                        .header("cookie", format!("mariner_session={token}"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            if poll.status() == StatusCode::OK {
                break;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "session never became live"
            );
            tokio::time::sleep(tokio::time::Duration::from_millis(250)).await;
        }

        // 2. End the session: 204, then the master is gone and so is the dir.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri(format!("/api/v1/hls/{session_id}"))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NO_CONTENT);

        let deadline = tokio::time::Instant::now() + tokio::time::Duration::from_secs(10);
        loop {
            let poll = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(&master_url)
                        .header("cookie", format!("mariner_session={token}"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            if poll.status() == StatusCode::NOT_FOUND {
                break;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "master still served after the session was ended"
            );
            tokio::time::sleep(tokio::time::Duration::from_millis(100)).await;
        }

        // The transcode is killed and the dir removed asynchronously — wait
        // for the removal to land instead of racing it.
        let deadline = tokio::time::Instant::now() + tokio::time::Duration::from_secs(10);
        loop {
            if std::fs::read_dir(&cache_dir).unwrap().count() == 0 {
                break;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "session dir not removed after the session was ended"
            );
            tokio::time::sleep(tokio::time::Duration::from_millis(100)).await;
        }

        // A second DELETE for the same session is a 404 — already ended.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri(format!("/api/v1/hls/{session_id}"))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);

        // 3. The slot is free: a new session starts immediately (the zombie
        // would otherwise hold it and make this request 503 after 15s).
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/items/{item_id}/hls"))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = res.status();
        assert_eq!(status, StatusCode::OK, "transcode slot must be freed");
    }
}
