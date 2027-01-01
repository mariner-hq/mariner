//! HLS adaptive-bitrate streaming endpoints.
//!
//! `GET /api/v1/items/:id/hls` starts a session; `GET /api/v1/hls/:session_id/*path`
//! serves playlists and segments from the cache.

use axum::Router;
use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{StatusCode, header};
use axum::response::Response;
use mariner_core::events::EventBus;
use mariner_core::parental::ContentRestriction;
use mariner_core::services::{
    HlsService, HlsSessionOptions, PlaybackRequest, PlaybackService, SegmentReaderPermit,
    StreamService,
};
use mariner_core::{ItemId, SubtitleId};
use serde::Deserialize;
use std::path::PathBuf;
use tokio::io::AsyncReadExt;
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
    #[serde(alias = "audio_track_index")]
    pub(crate) audio_index: Option<i64>,
    #[serde(default)]
    pub(crate) playback_sync: bool,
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
    /// An embedded bitmap subtitle track (PGS/DVD) to burn into the transcoded
    /// video. Omitted / none = no burn-in.
    #[serde(default)]
    pub(crate) subtitle_track_id: Option<String>,
    /// Explicit HDR/10-bit opt-in (default false = SDR tone-mapped).
    #[serde(default)]
    pub(crate) hdr: bool,
}

/// Query parameters for ending an HLS session. `client_session_id` lets the
/// server detach exactly this tab's reader from a shared producer instead of
/// every reader the user holds; legacy clients omit it and detach all of them.
#[derive(Debug, Deserialize)]
pub(crate) struct HlsEndQuery {
    /// The client's per-tab/device identity, if it sent one at start.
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
        ("playback_sync" = Option<bool>, Query, description = "After playback-sync transport_read_only discovery, send true on every mint including retries and seeks. Suppresses history writes, not authorization or stream events."),
        ("start_seconds" = Option<f64>, Query, description = "Where in the source the transcode begins, in seconds (resume/far-seek). Omitted or 0 = from the start."),
        ("client_session_id" = Option<String>, Query, description = "The client's per-tab/device identity: a new session from the same client replaces its previous session; other clients' sessions are left running."),
        ("audio_index" = Option<i64>, Query, description = "Absolute audio track_index from technical-info. Omit for legacy selection."),
        ("audio_track_index" = Option<i64>, Query, description = "TV alias for audio_index. Supply only one spelling."),
        ("subtitle_track_id" = Option<String>, Query, description = "Embedded bitmap subtitle track id (PGS/DVD) to burn into the transcoded video. Omitted = none; text tracks use the WebVTT endpoint instead."),
        ("hdr" = Option<bool>, Query, description = "Explicit HDR/10-bit opt-in. Omitted/false = SDR tone-mapped default.")
    ),
    responses(
        (status = 200, description = "HLS session created", body = HlsSessionResponse),
        (status = 400, description = "Malformed query or both audio_index and audio_track_index supplied", body = String, content_type = "text/plain"),
        (status = 401, description = "Authentication required"),
        (status = 404, description = "Item not found or file missing"),
        (status = 422, description = "Item restricted, audio index unavailable for this source revision, or source too low-res for any tier", body = crate::error::ErrorBody),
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

    // A negative or non-finite start position is a client error — never let it
    // reach ffmpeg's `-ss`.
    let start_seconds = match query.start_seconds {
        Some(s) if s.is_finite() && s >= 0.0 => s,
        Some(_) => {
            return Err(ApiError::UnprocessableEntity(
                "start_seconds must be a non-negative number".into(),
            ));
        }
        None => 0.0,
    };

    // The registry holds this opaque id in memory per live session, so cap it
    // at the trust boundary.
    if query
        .client_session_id
        .as_ref()
        .is_some_and(|id| id.len() > 128)
    {
        return Err(ApiError::UnprocessableEntity(
            "client_session_id must be at most 128 characters".into(),
        ));
    }

    let subtitle_track_id = query
        .subtitle_track_id
        .as_deref()
        .map(SubtitleId::parse_str)
        .transpose()?;

    let restriction = ContentRestriction::for_session(
        auth.is_admin(),
        auth.profile.max_content_rating.as_deref(),
        auth.pin_override_active,
    );

    let started = hls
        .start_session_with_history(
            &stream,
            (!query.playback_sync).then_some(&playback),
            &events,
            PlaybackRequest {
                item_id,
                user_id: auth.id(),
                is_admin: auth.is_admin(),
                restriction: restriction.clone(),
            },
            HlsSessionOptions {
                audio_index: query.audio_index,
                start_seconds,
                client_id: query.client_session_id,
                party_id: None,
                per_user_permit_key: None,
                subtitle_track_id,
                hdr: query.hdr,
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
            // Release the transcode slot: the client never learns its session
            // id, so nothing else would end it before the idle timeout.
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
        ("session_id" = String, Path, description = "HLS session ID"),
        ("client_session_id" = Option<String>, Query, description = "The client's per-tab/device identity as sent on start; detaches this tab's reader from a shared session. Omit to detach all of the caller's readers.")
    ),
    responses(
        (status = 204, description = "Session ended"),
        (status = 401, description = "Authentication required"),
        (status = 404, description = "Session not found or not owned by the caller", body = crate::error::ErrorBody),
        (status = 429, description = "Too many concurrent segment readers for this session", body = crate::error::ErrorBody),
        (status = 500, description = "Internal server error", body = crate::error::ErrorBody)
    ),
    tag = "streaming"
)]
pub(crate) async fn end_hls_session(
    State(hls): State<HlsService>,
    auth: AuthUser,
    Path(session_id): Path<String>,
    Query(query): Query<HlsEndQuery>,
) -> Result<StatusCode, ApiError> {
    // Same trust-boundary cap as the start route; this id is compared against
    // in-memory reader keys.
    if query
        .client_session_id
        .as_ref()
        .is_some_and(|id| id.len() > 128)
    {
        return Err(ApiError::UnprocessableEntity(
            "client_session_id must be at most 128 characters".into(),
        ));
    }
    // Party-owned sessions are the room's: ending one requires current
    // membership, so a member who left cannot kill it. Solo sessions fall
    // through to `end_session`'s owner/reader rule.
    if !hls
        .can_end_session(&session_id, &auth.id(), auth.is_admin())
        .await
    {
        return Err(ApiError::NotFound("session not found".into()));
    }
    hls.end_session_with_client(
        &session_id,
        &auth.id(),
        auth.is_admin(),
        query.client_session_id.as_deref(),
    )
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
    // Bind the session to its owner: a valid cookie plus a UUID must not bypass
    // the grants checked at start. This runs before the dir touch so a foreign
    // request cannot keep the idle watchdog from firing.
    if !hls
        .session_owner(&stream.pool(), &session_id, &auth.id(), auth.is_admin())
        .await
    {
        return Err(hls_file_not_found());
    }

    serve_hls_session_file(&hls, &session_id, &file_path, auth.id().as_str()).await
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
    requester_key: &str,
) -> Result<Response, ApiError> {
    let session_dir = match hls.session_dir(session_id) {
        Some(dir) => dir,
        // Not a well-formed UUID: never join it into the cache path (a `..`
        // session id would escape). 404 keeps the format private.
        None => return Err(hls_file_not_found()),
    };

    // Traversal guard: the resolved path must stay within the session dir.
    let resolved = normalize_hls_path(&session_dir, file_path).await?;

    let is_segment = file_path.ends_with(".ts");

    // A `.ts` is served only once ffmpeg has closed it and its tier playlist
    // references it; a guessed or still-writing segment is a 404, never a
    // truncated body.
    if is_segment
        && !mariner_core::services::hls::segment_is_complete(&session_dir, file_path).await
    {
        return Err(hls_file_not_found());
    }

    // Bound concurrent segment bodies per session; a stuck or looping client
    // gets 429 instead of unbounded readers.
    let reader_permit: Option<SegmentReaderPermit> = if is_segment {
        match hls.try_acquire_segment_reader(session_id, file_path).await {
            Some(permit) => Some(permit),
            None => {
                return Err(ApiError::TooManyRequests(
                    "too many concurrent segment readers for this HLS session".into(),
                ));
            }
        }
    } else {
        None
    };

    // Bump the dir mtime so the idle watchdog leaves the session alone.
    if let Err(e) = mariner_core::touch_session_dir(&session_dir).await {
        tracing::warn!(
            session_id = %session_id,
            error = %e,
            "failed to touch HLS session dir; session may expire prematurely"
        );
    }

    // Only segment requests advance the pause clock and resume a suspended
    // transcode: a paused hls.js client keeps polling the playlist, so
    // playlist polls must not count.
    if is_segment {
        hls.note_segment_request(session_id, requester_key, &session_dir, file_path)
            .await;
    }

    match tokio::fs::File::open(&resolved).await {
        Ok(file) => {
            let metadata = file
                .metadata()
                .await
                .map_err(|e| ApiError::Internal(format!("failed to stat HLS file: {e}")))?;

            let content_type = mime_for_path(file_path);
            let file_size = metadata.len();

            // Segments go through the stall guard so a client that stops
            // draining is aborted and releases its permit; playlists are small
            // and use the plain reader.
            let body = match reader_permit {
                Some(permit) => stalled_reader_body(file, hls.segment_stall_timeout(), permit),
                None => {
                    // 64 KiB chunks: tokio-util's 8 KiB default costs 250-500
                    // read syscalls for a 2-4 MB segment.
                    Body::from_stream(ReaderStream::with_capacity(file, 64 * 1024))
                }
            };

            let mut response = Response::builder()
                .status(StatusCode::OK)
                .header(header::CONTENT_TYPE, content_type)
                .header(header::CONTENT_LENGTH, file_size.to_string());

            // Playlists change as segments are written; segments cache briefly.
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

/// Chunk size for a segment response body; matches the direct-play path's
/// 64 KiB buffer.
const SEGMENT_CHUNK_BYTES: usize = 64 * 1024;

/// How many chunks the response pump may buffer ahead of the client. Small on
/// purpose: the bounded channel is what propagates backpressure, so a stalled
/// reader blocks the pump (and trips the stall timeout) instead of growing an
/// unbounded in-memory segment.
const SEGMENT_CHANNEL_DEPTH: usize = 2;

/// Stream a segment body with a stalled-reader guard.
///
/// A background pump reads the file and offers each chunk to a bounded
/// channel. `tx.send` only completes when the consumer drains a slot, so
/// `tokio::time::timeout` on it measures real client progress: a client that
/// stops draining bytes trips the timeout, the pump exits (dropping the
/// channel and its reader permit), and the response ends — no task is left
/// wedged on a dead socket. The pump also exits when the body is dropped
/// (`tx.closed()`), so a client disconnect releases everything immediately.
fn stalled_reader_body<P: Send + 'static>(
    mut file: tokio::fs::File,
    stall: std::time::Duration,
    permit: P,
) -> Body {
    let (tx, rx) =
        tokio::sync::mpsc::channel::<Result<bytes::Bytes, std::io::Error>>(SEGMENT_CHANNEL_DEPTH);
    tokio::spawn(async move {
        // The permit lives until the pump exits — a stalled reader therefore
        // holds its slot only for the timeout window.
        let _permit = permit;
        let mut buf = vec![0u8; SEGMENT_CHUNK_BYTES];
        loop {
            let read = tokio::select! {
                _ = tx.closed() => break,
                read = file.read(&mut buf) => read,
            };
            let read = match read {
                Ok(0) => break, // EOF: the segment is fully sent.
                Ok(n) => n,
                Err(e) => {
                    let _ = tx.try_send(Err(e));
                    break;
                }
            };
            let chunk = Ok(bytes::Bytes::copy_from_slice(&buf[..read]));
            let sent = tokio::select! {
                _ = tx.closed() => break,
                sent = tokio::time::timeout(stall, tx.send(chunk)) => sent,
            };
            match sent {
                Ok(Ok(())) => {}
                Ok(Err(_)) => break, // receiver dropped
                Err(_) => {
                    tracing::warn!(
                        stall_s = stall.as_secs(),
                        "HLS segment reader stalled; dropping the response"
                    );
                    // Best-effort: surface a timeout if the consumer still polls;
                    // dropping the channel otherwise ends it.
                    let _ = tx.try_send(Err(std::io::Error::new(
                        std::io::ErrorKind::TimedOut,
                        "HLS segment reader stalled",
                    )));
                    break;
                }
            }
        }
    });
    let stream = futures::stream::unfold(rx, |mut rx| async move {
        rx.recv().await.map(|item| (item, rx))
    });
    Body::from_stream(stream)
}

/// Resolve an MIME type for an HLS file path.
fn mime_for_path(path: &str) -> &'static str {
    if path.ends_with(".m3u8") {
        "application/vnd.apple.mpegurl"
    } else if path.ends_with(".ts") {
        "video/mp2t"
    } else if path.ends_with(".m4s") {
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
    // The lexical guard lives in the media crate: it strips the wildcard's
    // leading slash, rejects `..`/NUL, and keeps the path under the session dir.
    let resolved = mariner_core::services::hls::resolve_session_file_path(session_dir, file_path)
        .ok_or_else(|| ApiError::BadRequest("invalid HLS file path".into()))?;

    // One canonicalize suffices: the cache dir is canonical already (realpath on
    // a network FS is slow), so only symlinks inside the session dir need it.
    match tokio::fs::canonicalize(&resolved).await {
        Ok(canon) => {
            if !canon.starts_with(session_dir) {
                return Err(ApiError::BadRequest("path traversal detected".into()));
            }
            Ok(canon)
        }
        Err(_) => {
            // Cannot canonicalize (a still-running transcode has no dir yet);
            // the lexical check above already proved containment.
            Ok(resolved)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hls_contract_documents_conflicting_audio_parameters() {
        let spec: serde_json::Value =
            serde_json::from_str(&crate::openapi_json().unwrap()).unwrap();
        let response = &spec["paths"]["/api/v1/items/{id}/hls"]["get"]["responses"]["400"];
        for name in ["audio_index", "audio_track_index"] {
            assert!(
                response["description"]
                    .as_str()
                    .unwrap_or_default()
                    .contains(name)
            );
        }
        assert!(response["content"]["text/plain"].is_object());
    }

    #[test]
    fn tv_and_web_audio_parameters_select_the_same_stream_without_ambiguity() {
        let parse = |query: &str| {
            Query::<HlsStartQuery>::try_from_uri(&format!("/hls?{query}").parse().unwrap())
        };
        for key in ["audio_index", "audio_track_index"] {
            assert_eq!(parse(&format!("{key}=2")).unwrap().audio_index, Some(2));
            assert!(parse(&format!("{key}=bogus")).is_err());
        }
        assert!(parse("audio_index=1&audio_track_index=2").is_err());
        assert_eq!(parse("").unwrap().audio_index, None);
    }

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
        // Mirror production: the service canonicalizes the cache dir at construction.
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
        // A `..` (or any non-UUID) session id must be rejected before it is
        // joined into the cache path, or it can read arbitrary files.
        use crate::test_helpers::authenticated_test_state;
        use axum::body::Body;
        use axum::http::{Request, StatusCode};
        use http_body_util::BodyExt;
        use tower::util::ServiceExt;

        let (state, token, _db) = authenticated_test_state().await;
        let app = router().with_state(state);

        for uri in [
            // Percent-encoded `..` decodes in axum's Path extractor — must 404,
            // never resolve to a file.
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

    /// Everything an HLS route test needs, kept alive for the test's
    /// duration (the tempdir holds the input file and the cache).
    struct HlsTestEnv {
        state: crate::AppState,
        app: axum::Router<()>,
        token: String,
        item_id: String,
        library_id: mariner_core::LibraryId,
        input: std::path::PathBuf,
        cache_dir: std::path::PathBuf,
        _tmp: tempfile::TempDir,
        db: mariner_core::test_support::TestDb,
    }

    impl HlsTestEnv {
        fn cookie(&self) -> String {
            format!("mariner_session={}", self.token)
        }

        /// Start an HLS session through the route; returns `(status, body)`.
        async fn start(
            &self,
            token: &str,
            client_session_id: Option<&str>,
        ) -> (StatusCode, serde_json::Value) {
            use axum::body::Body;
            use axum::http::Request;
            use http_body_util::BodyExt;
            use tower::util::ServiceExt;

            let mut uri = format!("/api/v1/items/{}/hls", self.item_id);
            if let Some(client) = client_session_id {
                uri.push_str(&format!("?client_session_id={client}"));
            }
            let res = self
                .app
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
            let status = res.status();
            let bytes = res.into_body().collect().await.unwrap().to_bytes();
            let body = serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null);
            (status, body)
        }

        /// GET an HLS URL as `token`.
        async fn get(&self, token: &str, uri: &str) -> axum::response::Response {
            use axum::body::Body;
            use axum::http::Request;
            use tower::util::ServiceExt;
            self.app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(uri)
                        .header("cookie", format!("mariner_session={token}"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap()
        }

        /// Poll `master.m3u8` until it is served (or fail after 20 s).
        async fn wait_for_master(&self, token: &str, session_id: &str) {
            use axum::http::StatusCode;
            let master = format!("/api/v1/hls/{session_id}/master.m3u8");
            let deadline = tokio::time::Instant::now() + tokio::time::Duration::from_secs(20);
            loop {
                let res = self.get(token, &master).await;
                if res.status() == StatusCode::OK {
                    return;
                }
                assert!(
                    tokio::time::Instant::now() < deadline,
                    "master.m3u8 never appeared — the session did not become live"
                );
                tokio::time::sleep(tokio::time::Duration::from_millis(100)).await;
            }
        }

        /// Poll until the cache dir has no session dirs (or fail after 15 s).
        async fn wait_for_cache_empty(&self) {
            let deadline = tokio::time::Instant::now() + tokio::time::Duration::from_secs(15);
            loop {
                let cache_empty = std::fs::read_dir(&self.cache_dir)
                    .map(|entries| entries.count() == 0)
                    .unwrap_or(false);
                // The session is removed from the registry just after the cache
                // dir is torn down; wait for both or the `active_sessions()`
                // assertion below races the teardown.
                if cache_empty && self.state.hls_service.active_sessions() == 0 {
                    return;
                }
                assert!(
                    tokio::time::Instant::now() < deadline,
                    "session dir or active session not cleared in time"
                );
                tokio::time::sleep(tokio::time::Duration::from_millis(100)).await;
            }
        }
    }

    /// Seed a probe-able media item plus an HLS service with its own cache
    /// dir. Returns `None` (skip) when ffmpeg is unavailable.
    async fn hls_test_env(nvenc: bool, input_seconds: u64) -> Option<HlsTestEnv> {
        hls_test_env_with_guards(nvenc, input_seconds, None).await
    }

    /// [`hls_test_env`] with optional lifecycle bounds — a shortened
    /// last-reader grace and source-check interval for fast tests.
    async fn hls_test_env_with_guards(
        nvenc: bool,
        input_seconds: u64,
        lifecycle_guards: Option<(tokio::time::Duration, tokio::time::Duration)>,
    ) -> Option<HlsTestEnv> {
        hls_test_env_custom(nvenc, input_seconds, lifecycle_guards, true, None, None).await
    }

    /// Full test-environment seam: optional audio, supervisor limits and
    /// teardown grace override for lifecycle tests.
    async fn hls_test_env_custom(
        nvenc: bool,
        input_seconds: u64,
        lifecycle_guards: Option<(tokio::time::Duration, tokio::time::Duration)>,
        with_audio: bool,
        supervisor_limits: Option<mariner_core::services::HlsSupervisorLimits>,
        teardown_grace_seconds: Option<u64>,
    ) -> Option<HlsTestEnv> {
        use mariner_core::LibraryType;
        use mariner_core::ProbedTechnicalInfo;
        use mariner_core::models::technical_info::store_probe_result;
        use mariner_core::services::HlsService;
        use mariner_core::test_support;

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

        // A real 1280x720 h264 (+aac unless testing video-only) source → two
        // active tiers. End-session uses 60 s so its transcode is still live;
        // other tests keep it short. Ultrafast keeps generation fast.
        let input = tmp.path().join("input.mp4");
        let mut args: Vec<String> = vec![
            "-y".into(),
            "-f".into(),
            "lavfi".into(),
            "-i".into(),
            format!("testsrc=duration={input_seconds}:size=1280x720:rate=30"),
        ];
        if with_audio {
            args.extend([
                "-f".into(),
                "lavfi".into(),
                "-i".into(),
                format!("sine=frequency=440:duration={input_seconds}"),
            ]);
        }
        args.extend([
            "-c:v".into(),
            "libx264".into(),
            "-preset".into(),
            "ultrafast".into(),
        ]);
        if with_audio {
            args.extend(["-c:a".into(), "aac".into()]);
        }
        args.extend(["-t".into(), input_seconds.to_string()]);
        let generated = tokio::process::Command::new("ffmpeg")
            .args(&args)
            .arg(&input)
            .status()
            .await
            .expect("failed to spawn ffmpeg for test input");
        if !generated.success() {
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
            audio_codec: with_audio.then(|| "aac".to_string()),
            audio_channels: with_audio.then_some(2),
            resolution_width: Some(1280),
            resolution_height: Some(720),
            duration_seconds: Some(2.0),
            ..ProbedTechnicalInfo::default()
        };
        store_probe_result(&db.pool, &db.handle, item.id.clone(), &probe)
            .await
            .expect("store probe");

        let cache = tmp.path().join("hls-cache");
        let mut hls_service = HlsService::new(cache.clone(), 3600, 1, 1);
        if nvenc {
            hls_service = hls_service.with_nvenc();
        }
        if let Some((last_reader_grace, source_check)) = lifecycle_guards {
            hls_service = hls_service.with_lifecycle_guards(last_reader_grace, source_check);
        }
        if let Some(limits) = supervisor_limits {
            hls_service = hls_service.with_supervisor_limits(limits);
        }
        if let Some(grace) = teardown_grace_seconds {
            let pause = 20;
            hls_service = hls_service.with_grace_periods(pause, grace);
        }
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
        let app = crate::create_router(state.clone(), Vec::new());
        Some(HlsTestEnv {
            state,
            app,
            token,
            item_id: item.id.to_string(),
            library_id: lib.id,
            input,
            cache_dir: cache,
            _tmp: tmp,
            db,
        })
    }

    /// End-to-end generated-PGS proof: list the embedded bitmap track (burnable
    /// true, servable false), start a real HLS route session with
    /// `subtitle_track_id`, and decode a produced segment to assert the white
    /// PGS box is burned into the frame.
    #[tokio::test]
    async fn hls_burns_generated_pgs_bitmap_into_the_transcoded_segment() {
        use axum::body::Body;
        use axum::http::{Request, StatusCode};
        use http_body_util::BodyExt;
        use mariner_core::test_support;
        use tower::util::ServiceExt;

        let Some(env) = hls_pgs_test_env().await else {
            return;
        };
        let track_id = env.subtitle_track_id.clone();

        // DTO surface: the track is listed, not servable as WebVTT, but burnable.
        let list = env
            .get(
                &env.token,
                &format!("/api/v1/items/{}/subtitles", env.item_id),
            )
            .await;
        assert_eq!(list.status(), StatusCode::OK);
        let bytes = list.into_body().collect().await.unwrap().to_bytes();
        let tracks: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let pgs = tracks
            .as_array()
            .and_then(|rows| {
                rows.iter()
                    .find(|row| row["id"].as_str() == Some(track_id.as_str()))
            })
            .expect("listed PGS track");
        assert_eq!(pgs["format"], "hdmv_pgs_subtitle");
        assert_eq!(pgs["servable"], false);
        assert_eq!(pgs["burnable"], true);

        let res = env
            .app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/api/v1/items/{}/hls?subtitle_track_id={}",
                        env.item_id, track_id
                    ))
                    .header("cookie", env.cookie())
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK, "burned HLS session starts");
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let session_id = body["session_id"].as_str().expect("session id").to_string();
        env.wait_for_master(&env.token.clone(), &session_id).await;

        let segment = env
            .cache_dir
            .join(&session_id)
            .join("source")
            .join("segment_000.ts");
        let deadline = tokio::time::Instant::now() + tokio::time::Duration::from_secs(15);
        while !segment.exists() || std::fs::metadata(&segment).map(|m| m.len()).unwrap_or(0) == 0 {
            assert!(
                tokio::time::Instant::now() < deadline,
                "segment never appeared"
            );
            tokio::time::sleep(tokio::time::Duration::from_millis(100)).await;
        }
        let frame = test_support::decode_frame_rgb24(&segment, 1.0)
            .await
            .expect("decode segment frame");
        // 320x240 RGB24 output; the sample PGS box spans x=80..240, y=180..220.
        let pixel = |x: usize, y: usize| {
            let offset = (y * 320 + x) * 3;
            [frame[offset], frame[offset + 1], frame[offset + 2]]
        };
        let burned = pixel(160, 200);
        assert!(
            burned.iter().all(|channel| *channel > 180),
            "the white PGS box must be burned into the HLS segment, got {burned:?}"
        );
        assert!(
            pixel(10, 10).iter().all(|channel| *channel < 60),
            "outside the subtitle box the black source stays black"
        );

        // The HLS output must keep going after the final cue (ends at 2.0 s)
        // through the 5 s fixture; `shortest=1` used to truncate it there.
        let after = test_support::decode_frame_rgb24(&segment, 3.5)
            .await
            .expect("decode HLS frame after the last subtitle cue");
        assert_eq!(after.len(), 320 * 240 * 3);
        let after_box = &after[(200 * 320 + 160) * 3..(200 * 320 + 160) * 3 + 3];
        assert!(
            after_box.iter().all(|channel| *channel < 60),
            "the HLS output must continue unburned after the last cue: {after_box:?}"
        );

        // Release the session and its slot before the tempdir is dropped.
        let res = env
            .app
            .clone()
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri(format!("/api/v1/hls/{session_id}"))
                    .header("cookie", env.cookie())
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NO_CONTENT);

        // A session anchored past the last cue still produces playable video.
        let res = env
            .app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/api/v1/items/{}/hls?subtitle_track_id={}&start_seconds=2.5",
                        env.item_id, track_id
                    ))
                    .header("cookie", env.cookie())
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK, "anchored HLS session starts");
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let anchored_id = body["session_id"]
            .as_str()
            .expect("anchored session id")
            .to_string();
        env.wait_for_master(&env.token.clone(), &anchored_id).await;
        let anchored_segment = env
            .cache_dir
            .join(&anchored_id)
            .join("source")
            .join("segment_000.ts");
        let deadline = tokio::time::Instant::now() + tokio::time::Duration::from_secs(15);
        while !anchored_segment.exists()
            || std::fs::metadata(&anchored_segment)
                .map(|m| m.len())
                .unwrap_or(0)
                == 0
        {
            assert!(
                tokio::time::Instant::now() < deadline,
                "anchored segment never appeared"
            );
            tokio::time::sleep(tokio::time::Duration::from_millis(100)).await;
        }
        let frame = test_support::decode_frame_rgb24(&anchored_segment, 0.5)
            .await
            .expect("decode anchored segment frame");
        assert_eq!(frame.len(), 320 * 240 * 3);
        let frame_box = &frame[(200 * 320 + 160) * 3..(200 * 320 + 160) * 3 + 3];
        assert!(
            frame_box.iter().all(|channel| *channel < 60),
            "a session anchored past the last cue must not contain the burned box: {frame_box:?}"
        );
        let res = env
            .app
            .clone()
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri(format!("/api/v1/hls/{anchored_id}"))
                    .header("cookie", env.cookie())
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NO_CONTENT);
    }

    /// Guest HLS uses the same burn-in parameter and produces the burned
    /// bitmap pixels through the token-scoped route.
    #[tokio::test]
    async fn guest_hls_burns_generated_pgs_bitmap_through_the_share_route() {
        use axum::body::Body;
        use axum::http::{Request, StatusCode};
        use http_body_util::BodyExt;
        use mariner_core::test_support;
        use tower::util::ServiceExt;

        let Some(env) = hls_pgs_test_env().await else {
            return;
        };
        let res = env
            .app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/share-tokens")
                    .header("cookie", env.cookie())
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "scope_type": "library",
                            "scope_id": env.library_id.to_string()
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::CREATED);
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        let share: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let token = share["token"].as_str().expect("share token").to_string();

        let res = env
            .app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/api/v1/share/{token}/items/{}/hls?subtitle_track_id={}",
                        env.item_id, env.subtitle_track_id
                    ))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK, "guest burned session starts");
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let session_id = body["session_id"].as_str().expect("session id").to_string();
        let master = body["master_playlist_url"]
            .as_str()
            .expect("master playlist url")
            .to_string();

        let deadline = tokio::time::Instant::now() + tokio::time::Duration::from_secs(20);
        loop {
            let res = env
                .app
                .clone()
                .oneshot(Request::builder().uri(&master).body(Body::empty()).unwrap())
                .await
                .unwrap();
            if res.status() == StatusCode::OK {
                break;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "guest master never appeared"
            );
            tokio::time::sleep(tokio::time::Duration::from_millis(100)).await;
        }

        let segment = env
            .cache_dir
            .join(&session_id)
            .join("source")
            .join("segment_000.ts");
        let frame = test_support::decode_frame_rgb24(&segment, 1.0)
            .await
            .expect("decode guest segment frame");
        let offset = (200 * 320 + 160) * 3;
        let burned = [frame[offset], frame[offset + 1], frame[offset + 2]];
        assert!(
            burned.iter().all(|channel| *channel > 180),
            "guest HLS must burn the PGS box, got {burned:?}"
        );

        let res = env
            .app
            .clone()
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri(format!("/api/v1/share/{token}/hls/{session_id}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NO_CONTENT);
    }

    struct HlsPgsTestEnv {
        env: HlsTestEnv,
        subtitle_track_id: String,
    }

    impl std::ops::Deref for HlsPgsTestEnv {
        type Target = HlsTestEnv;
        fn deref(&self) -> &Self::Target {
            &self.env
        }
    }

    async fn hls_pgs_test_env() -> Option<HlsPgsTestEnv> {
        use mariner_core::LibraryType;
        use mariner_core::ProbedTechnicalInfo;
        use mariner_core::models::technical_info::store_probe_result;
        use mariner_core::services::{HlsService, SubtitleService};
        use mariner_core::test_support;
        use mariner_core::{NewSubtitle, SubtitleSource};

        let db = test_support::test_db().await;
        let tmp = tempfile::tempdir().expect("tempdir");
        let input = test_support::generate_pgs_sample_video(tmp.path()).await?;

        let lib =
            test_support::seed_library(&db.handle, "hls-pgs-lib", LibraryType::Movie, "").await;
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
        store_probe_result(
            &db.pool,
            &db.handle,
            item.id.clone(),
            &ProbedTechnicalInfo {
                container: Some("matroska,webm".into()),
                video_codec: Some("h264".into()),
                audio_codec: Some("aac".into()),
                resolution_width: Some(320),
                resolution_height: Some(240),
                duration_seconds: Some(3.0),
                ..ProbedTechnicalInfo::default()
            },
        )
        .await
        .expect("store probe");
        let now = test_support::now_secs();
        mariner_core::models::subtitle::insert_or_ignore(
            &db.handle,
            &NewSubtitle {
                media_item_id: item.id.clone(),
                language: Some("eng".into()),
                title: None,
                format: "hdmv_pgs_subtitle".into(),
                source: SubtitleSource::Embedded,
                forced: false,
                is_default: false,
                hearing_impaired: false,
                track_index: Some(2),
                file_path: None,
                converted_path: None,
                provider: None,
                provider_file_id: None,
                created_at: now,
                updated_at: now,
            },
        )
        .await
        .expect("insert PGS track");
        let rows = mariner_core::models::subtitle::find_by_media_item_id(&db.pool, item.id.clone())
            .await
            .expect("subtitle rows");
        let subtitle_track_id = rows
            .iter()
            .find(|row| row.format == "hdmv_pgs_subtitle")
            .expect("PGS row")
            .id
            .to_string();

        let cache = tmp.path().join("hls-cache");
        let subtitle_service =
            SubtitleService::with_cache_dir(db.pool.clone(), tmp.path().join("subs"))
                .with_write_actor(db.handle.clone())
                .with_pre_extract(false);
        let hls_service = HlsService::new(cache.clone(), 3600, 1, 1)
            .with_subtitle_service(subtitle_service.clone());
        let state = crate::AppState::new(db.pool.clone(), None)
            .with_hls(hls_service)
            .with_subtitles(subtitle_service)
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
        let app = crate::create_router(state.clone(), Vec::new());
        Some(HlsPgsTestEnv {
            env: HlsTestEnv {
                state,
                app,
                token,
                item_id: item.id.to_string(),
                library_id: lib.id,
                input,
                cache_dir: cache,
                _tmp: tmp,
                db,
            },
            subtitle_track_id,
        })
    }

    /// The full playback path: a session whose hardware encoder fails at
    /// startup must fall back to software and still produce a playable
    /// master playlist. Reproduces the broken-NVENC-in-a-container failure:
    /// the HLS service claims `h264_nvenc`, ffmpeg exits 1 before writing
    /// anything, and the session must self-heal instead of 404ing forever.
    #[tokio::test]
    async fn hls_falls_back_to_software_when_hardware_encoder_fails_at_startup() {
        use axum::http::StatusCode;

        let Some(env) = hls_test_env(true, 2).await else {
            return;
        };

        let (status, body) = env.start(&env.token.clone(), None).await;
        assert_eq!(status, StatusCode::OK, "session must be created");
        let session_id = body["session_id"].as_str().expect("session id").to_string();
        env.wait_for_master(&env.token.clone(), &session_id).await;
    }

    /// Leaving a stream must not leave a zombie transcode behind: ending the
    /// session (the last reader detaching) kills the ffmpeg process, removes
    /// the session dir, and frees the single transcode slot so the next
    /// playback attempt starts immediately instead of 503ing with `Busy`.
    #[tokio::test]
    async fn sync_hls_mints_leave_the_playback_revision_untouched() {
        let Some(env) = hls_test_env(false, 2).await else {
            return;
        };
        let base = format!("/api/v1/items/{}", env.item_id);
        for start in [0, 1] {
            let minted = env
                .get(
                    &env.token,
                    &format!(
                        "{base}/hls?playback_sync=true&start_seconds={start}&client_session_id=sync"
                    ),
                )
                .await;
            assert_eq!(minted.status(), StatusCode::OK);
            let response = env.get(&env.token, &format!("{base}/playback-sync")).await;
            assert_eq!(
                crate::test_helpers::body_json(response).await["revision"],
                0
            );
        }
    }

    #[tokio::test]
    async fn ending_a_session_frees_the_transcode_slot() {
        use axum::body::Body;
        use axum::http::{Request, StatusCode};
        use tower::util::ServiceExt;

        let Some(env) = hls_test_env_with_guards(
            false,
            60,
            Some((
                tokio::time::Duration::from_millis(200),
                tokio::time::Duration::from_secs(1),
            )),
        )
        .await
        else {
            return;
        };

        let (status, body) = env.start(&env.token.clone(), None).await;
        assert_eq!(status, StatusCode::OK, "session must be created");
        let session_id = body["session_id"].as_str().expect("session id").to_string();
        env.wait_for_master(&env.token.clone(), &session_id).await;
        let master_url = format!("/api/v1/hls/{session_id}/master.m3u8");

        let res = env
            .app
            .clone()
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri(format!("/api/v1/hls/{session_id}"))
                    .header("cookie", env.cookie())
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NO_CONTENT);

        let deadline = tokio::time::Instant::now() + tokio::time::Duration::from_secs(10);
        loop {
            let poll = env.get(&env.token.clone(), &master_url).await;
            if poll.status() == StatusCode::NOT_FOUND {
                break;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "master still served after the session was ended"
            );
            tokio::time::sleep(tokio::time::Duration::from_millis(100)).await;
        }

        // Teardown is async; wait for it to land instead of racing it.
        env.wait_for_cache_empty().await;

        let res = env
            .app
            .clone()
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri(format!("/api/v1/hls/{session_id}"))
                    .header("cookie", env.cookie())
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);

        // The slot is free: a leftover zombie would still hold it and 503 here.
        let (status, _) = env.start(&env.token.clone(), Some("tab-reopen")).await;
        assert_eq!(status, StatusCode::OK, "transcode slot must be freed");
    }

    /// When the last reader disconnects (DELETE, the player's unmount signal),
    /// the producer is cancelled within the short last-reader grace — not 180 s
    /// later via the idle watchdog.
    #[tokio::test]
    async fn reader_disconnect_cancels_the_producer_within_grace() {
        use axum::body::Body;
        use axum::http::{Request, StatusCode};
        use tower::util::ServiceExt;

        let grace = tokio::time::Duration::from_millis(300);
        let Some(env) = hls_test_env_with_guards(
            false,
            60,
            Some((grace, tokio::time::Duration::from_secs(5))),
        )
        .await
        else {
            return;
        };

        let (status, body) = env.start(&env.token.clone(), Some("tab-close")).await;
        assert_eq!(status, StatusCode::OK);
        let session_id = body["session_id"].as_str().expect("session id").to_string();
        env.wait_for_master(&env.token.clone(), &session_id).await;

        assert_eq!(env.state.hls_service.active_sessions(), 1);
        let started = tokio::time::Instant::now();
        let res = env
            .app
            .clone()
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri(format!(
                        "/api/v1/hls/{session_id}?client_session_id=tab-close"
                    ))
                    .header("cookie", env.cookie())
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NO_CONTENT);
        // The producer is NOT killed synchronously: the grace protects a
        // reload that reclaims the same producer.
        assert_eq!(
            env.state.hls_service.active_sessions(),
            1,
            "a live producer is cancelled after the last-reader grace"
        );

        env.wait_for_cache_empty().await;
        assert!(
            started.elapsed() < tokio::time::Duration::from_secs(10),
            "the producer must be reaped within the grace, not the 180 s idle watchdog"
        );
        assert_eq!(env.state.hls_service.active_sessions(), 0);
    }

    /// Two clients on the same item share ONE producer, and it stops only
    /// when the refcount hits zero.
    #[tokio::test]
    async fn two_clients_on_the_same_item_share_one_producer() {
        use axum::body::Body;
        use axum::http::{Request, StatusCode};
        use tower::util::ServiceExt;

        // Teardown grace 0 keeps this sharing test focused on the live producer:
        // if the short clip finishes before the readers detach, a completed output
        // would otherwise stay retained for the normal reuse grace.
        let Some(env) = hls_test_env_custom(false, 60, None, true, None, Some(0)).await else {
            return;
        };
        let bob = mariner_core::test_support::seed_user(&env.db.handle, "bob", false).await;
        mariner_core::models::user_library::grant(
            &env.db.handle,
            bob.id.clone(),
            env.library_id.clone(),
        )
        .await
        .expect("grant bob");
        let bob_token = mariner_core::test_support::seed_session(&env.db.handle, &bob.id)
            .await
            .token;

        let (status_a, body_a) = env.start(&env.token.clone(), Some("tab-a")).await;
        assert_eq!(status_a, StatusCode::OK);
        let session_a = body_a["session_id"]
            .as_str()
            .expect("session id")
            .to_string();
        env.wait_for_master(&env.token.clone(), &session_a).await;

        let (status_b, body_b) = env.start(&bob_token, Some("tab-b")).await;
        assert_eq!(status_b, StatusCode::OK);
        let session_b = body_b["session_id"]
            .as_str()
            .expect("session id")
            .to_string();
        assert_eq!(
            session_a, session_b,
            "the same (item, source, anchor, ladder) key attaches to one producer"
        );
        assert_eq!(
            std::fs::read_dir(&env.cache_dir).unwrap().count(),
            1,
            "one producer dir, not one per client"
        );
        assert_eq!(
            env.state.hls_service.session_reader_count(&session_a).await,
            2
        );

        let delete = |cookie: String, client: &'static str| {
            let app = env.app.clone();
            let session_id = session_a.clone();
            async move {
                app.oneshot(
                    Request::builder()
                        .method("DELETE")
                        .uri(format!(
                            "/api/v1/hls/{session_id}?client_session_id={client}"
                        ))
                        .header("cookie", cookie)
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap()
            }
        };

        assert_eq!(
            delete(env.cookie(), "tab-a").await.status(),
            StatusCode::NO_CONTENT
        );
        assert_eq!(env.state.hls_service.active_sessions(), 1);
        assert!(
            std::fs::read_dir(&env.cache_dir).unwrap().count() == 1,
            "the producer survives while a reader remains"
        );

        assert_eq!(
            delete(format!("mariner_session={bob_token}"), "tab-b")
                .await
                .status(),
            StatusCode::NO_CONTENT
        );
        env.wait_for_cache_empty().await;
        assert_eq!(env.state.hls_service.active_sessions(), 0);
    }

    /// Removing the source fails the session cleanly and tears down its dir,
    /// so the client falls back down the playback ladder instead of hanging on
    /// a dead session.
    #[tokio::test]
    async fn source_removal_fails_the_session_cleanly() {
        use axum::http::StatusCode;

        let Some(env) = hls_test_env_with_guards(
            false,
            60,
            Some((
                tokio::time::Duration::from_secs(3),
                tokio::time::Duration::from_millis(100),
            )),
        )
        .await
        else {
            return;
        };

        let (status, body) = env.start(&env.token.clone(), Some("tab-src")).await;
        assert_eq!(status, StatusCode::OK);
        let session_id = body["session_id"].as_str().expect("session id").to_string();
        env.wait_for_master(&env.token.clone(), &session_id).await;

        // The mount disappears or the file is replaced while the transcode
        // runs: the next source fingerprint must fail the session.
        std::fs::remove_file(&env.input).expect("remove source");
        let master = format!("/api/v1/hls/{session_id}/master.m3u8");
        let deadline = tokio::time::Instant::now() + tokio::time::Duration::from_secs(15);
        loop {
            let res = env.get(&env.token.clone(), &master).await;
            if res.status() == StatusCode::NOT_FOUND {
                break;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "a source-loss session must fail instead of serving stale bytes"
            );
            tokio::time::sleep(tokio::time::Duration::from_millis(100)).await;
        }
        env.wait_for_cache_empty().await;
        assert_eq!(env.state.hls_service.active_sessions(), 0);
    }

    /// A `.ts` is served only once ffmpeg has closed it and its tier playlist
    /// references it; a guessed/future segment URL 404s.
    #[tokio::test]
    async fn incomplete_segment_is_not_served() {
        use axum::http::StatusCode;
        use http_body_util::BodyExt;

        let Some(env) = hls_test_env(false, 60).await else {
            return;
        };
        let (status, body) = env.start(&env.token.clone(), Some("tab-seg")).await;
        assert_eq!(status, StatusCode::OK);
        let session_id = body["session_id"].as_str().expect("session id").to_string();
        env.wait_for_master(&env.token.clone(), &session_id).await;

        let (tier, segment) = {
            let session_dir = env.cache_dir.join(&session_id);
            let mut found = None;
            for entry in std::fs::read_dir(&session_dir).expect("session dir") {
                let entry = entry.expect("entry");
                if !entry.file_type().expect("type").is_dir() {
                    continue;
                }
                let playlist =
                    std::fs::read_to_string(entry.path().join("playlist.m3u8")).unwrap_or_default();
                if let Some(segment) = playlist.lines().map(str::trim).find(|line| {
                    !line.is_empty() && !line.starts_with('#') && line.ends_with(".ts")
                }) {
                    found = Some((
                        entry.file_name().to_string_lossy().to_string(),
                        segment.to_string(),
                    ));
                    break;
                }
            }
            found.expect("a produced tier playlist with a referenced segment")
        };
        let served = env
            .get(
                &env.token.clone(),
                &format!("/api/v1/hls/{session_id}/{tier}/{segment}"),
            )
            .await;
        assert_eq!(served.status(), StatusCode::OK);
        let bytes = served.into_body().collect().await.unwrap().to_bytes();
        assert!(!bytes.is_empty(), "a complete segment has bytes");

        // A guessed future segment (not referenced — still being written or
        // never produced) must 404, never a partial body.
        let guessed = env
            .get(
                &env.token.clone(),
                &format!("/api/v1/hls/{session_id}/{tier}/segment_999.ts"),
            )
            .await;
        assert_eq!(guessed.status(), StatusCode::NOT_FOUND);
    }

    /// The segment-reader budget bounds one session's in-flight bodies; a
    /// stalled body releases its permit without affecting a healthy one.
    #[tokio::test]
    async fn stalled_segment_reader_is_dropped_without_affecting_another() {
        use http_body_util::BodyExt;
        use std::sync::Arc;

        let tmp = tempfile::tempdir().expect("tempdir");
        let path = tmp.path().join("segment.ts");
        // Several chunks, more than the bounded channel can buffer: a reader
        // that never drains must block the pump and trip the stall timeout.
        tokio::fs::write(&path, vec![7u8; 4 * SEGMENT_CHUNK_BYTES])
            .await
            .unwrap();

        let stall = tokio::time::Duration::from_millis(150);

        let healthy_sem = Arc::new(tokio::sync::Semaphore::new(1));
        let healthy_permit = healthy_sem.clone().acquire_owned().await.expect("permit");
        let healthy_file = tokio::fs::File::open(&path).await.expect("open");
        let healthy = stalled_reader_body(healthy_file, stall, healthy_permit);
        let healthy_bytes = healthy.collect().await.unwrap().to_bytes();
        assert_eq!(healthy_bytes.len(), 4 * SEGMENT_CHUNK_BYTES);

        // Never poll the stalled body: the pump trips the timeout and frees the
        // permit.
        let stalled_sem = Arc::new(tokio::sync::Semaphore::new(1));
        let stalled_permit = stalled_sem.clone().acquire_owned().await.expect("permit");
        let stalled_file = tokio::fs::File::open(&path).await.expect("open");
        let stalled = stalled_reader_body(stalled_file, stall, stalled_permit);
        tokio::time::sleep(tokio::time::Duration::from_millis(600)).await;
        assert!(
            stalled_sem.clone().try_acquire_owned().is_ok(),
            "a stalled reader must release its permit after the timeout"
        );
        drop(stalled);

        // The per-session budget: the service admits 4, then refuses a 5th.
        let cache_tmp = tempfile::tempdir().expect("cache");
        let service =
            mariner_core::services::HlsService::new(cache_tmp.path().join("hls"), 3600, 1, 1);
        let mut permits = Vec::new();
        for index in 0..4 {
            permits.push(
                service
                    .try_acquire_segment_reader("sess", &format!("1080p/segment_{index}.ts"))
                    .await
                    .expect("under the budget"),
            );
        }
        assert!(
            service
                .try_acquire_segment_reader("sess", "1080p/segment_4.ts")
                .await
                .is_none(),
            "the fifth concurrent segment reader is refused"
        );
        drop(permits.pop());
        assert!(
            service
                .try_acquire_segment_reader("sess", "1080p/segment_4.ts")
                .await
                .is_some(),
            "a released reader frees a slot"
        );
    }

    #[tokio::test]
    async fn video_only_source_transcodes_and_serves_segments() {
        use axum::http::StatusCode;

        let Some(env) = hls_test_env_custom(false, 2, None, false, None, None).await else {
            return;
        };
        let token = env.token.clone();
        let (status, body) = env.start(&token, Some("video-only")).await;
        assert_eq!(status, StatusCode::OK, "video-only session starts");
        let session_id = body["session_id"].as_str().expect("session id").to_string();
        env.wait_for_master(&token, &session_id).await;

        let master = format!("/api/v1/hls/{session_id}/master.m3u8");
        let res = env.get(&token, &master).await;
        assert_eq!(res.status(), StatusCode::OK);
        let body = http_body_util::BodyExt::collect(res.into_body())
            .await
            .unwrap()
            .to_bytes();
        let master_text = String::from_utf8_lossy(&body);
        assert!(
            !master_text.contains("mp4a") && !master_text.contains("AUDIO"),
            "video-only master must not advertise audio: {master_text}"
        );
        let variant = master_text
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty() && !line.starts_with('#'))
            .expect("master references a variant playlist");
        let playlist_url = format!("/api/v1/hls/{session_id}/{variant}");
        let res = env.get(&token, &playlist_url).await;
        assert_eq!(res.status(), StatusCode::OK);
        let playlist = http_body_util::BodyExt::collect(res.into_body())
            .await
            .unwrap()
            .to_bytes();
        let playlist_text = String::from_utf8_lossy(&playlist);
        let segment = playlist_text
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty() && !line.starts_with('#'))
            .expect("variant playlist references a segment");
        let segment_uri = variant
            .rsplit_once('/')
            .map(|(dir, _)| format!("/api/v1/hls/{session_id}/{dir}/{segment}"))
            .unwrap_or_else(|| format!("/api/v1/hls/{session_id}/{segment}"));
        let res = env.get(&token, &segment_uri).await;
        assert_eq!(
            res.status(),
            StatusCode::OK,
            "video-only segment must serve"
        );
    }

    #[tokio::test]
    async fn completed_output_is_reused_by_a_second_viewer_within_grace() {
        use axum::body::Body;
        use axum::http::{Request, StatusCode};
        use tower::util::ServiceExt;

        let Some(env) = hls_test_env_custom(
            false,
            2,
            Some((
                tokio::time::Duration::from_secs(2),
                tokio::time::Duration::from_secs(1),
            )),
            true,
            None,
            Some(180),
        )
        .await
        else {
            return;
        };
        let token = env.token.clone();
        let (status, body) = env.start(&token, Some("tab-a")).await;
        assert_eq!(status, StatusCode::OK);
        let session_id = body["session_id"].as_str().expect("session id").to_string();
        env.wait_for_master(&token, &session_id).await;

        let deadline = tokio::time::Instant::now() + tokio::time::Duration::from_secs(20);
        loop {
            if env.state.hls_service.session_completed(&session_id).await == Some(true) {
                break;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "short input never completed its transcode"
            );
            tokio::time::sleep(tokio::time::Duration::from_millis(100)).await;
        }

        // Viewer A closes while the completed output is inside teardown grace.
        let res = env
            .app
            .clone()
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri(format!("/api/v1/hls/{session_id}?client_session_id=tab-a"))
                    .header("cookie", env.cookie())
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NO_CONTENT);
        assert_eq!(
            std::fs::read_dir(&env.cache_dir).unwrap().count(),
            1,
            "completed output stays through teardown grace"
        );

        let bob = mariner_core::test_support::seed_user(&env.db.handle, "bob-reuse", false).await;
        mariner_core::models::user_library::grant(
            &env.db.handle,
            bob.id.clone(),
            env.library_id.clone(),
        )
        .await
        .expect("grant bob");
        let bob_token = mariner_core::test_support::seed_session(&env.db.handle, &bob.id)
            .await
            .token;

        let (status_b, body_b) = env.start(&bob_token, Some("tab-b")).await;
        assert_eq!(status_b, StatusCode::OK);
        assert_eq!(
            body_b["session_id"].as_str(),
            Some(session_id.as_str()),
            "second viewer attaches to the retained completed output"
        );
        assert_eq!(
            std::fs::read_dir(&env.cache_dir).unwrap().count(),
            1,
            "no second ffmpeg session was spawned"
        );
    }

    #[tokio::test]
    async fn stalled_producer_is_reaped_while_a_reader_keeps_polling() {
        use axum::http::StatusCode;

        let Some(env) = hls_test_env_custom(
            false,
            60,
            Some((
                tokio::time::Duration::from_secs(3),
                tokio::time::Duration::from_secs(1),
            )),
            true,
            Some(mariner_core::services::HlsSupervisorLimits {
                producer_stall_timeout_seconds: 1,
                ..Default::default()
            }),
            None,
        )
        .await
        else {
            return;
        };
        let token = env.token.clone();
        let (status, body) = env.start(&token, Some("tab-stall")).await;
        assert_eq!(status, StatusCode::OK);
        let session_id = body["session_id"].as_str().expect("session id").to_string();
        env.wait_for_master(&token, &session_id).await;
        let pid = env
            .state
            .hls_service
            .session_snapshots()
            .await
            .into_iter()
            .find(|snapshot| snapshot.session_id == session_id)
            .and_then(|snapshot| snapshot.transcode_pid)
            .expect("live transcode pid");
        let stopped = std::process::Command::new("kill")
            .args(["-STOP", &pid.to_string()])
            .status()
            .expect("kill -STOP");
        assert!(stopped.success(), "pause the test producer");

        let master = format!("/api/v1/hls/{session_id}/master.m3u8");
        let deadline = tokio::time::Instant::now() + tokio::time::Duration::from_secs(15);
        loop {
            // Keep polling like the player's manifest keepalive; the stall watchdog
            // must reap the producer independently of this HTTP activity.
            let res = env.get(&token, &master).await;
            let alive = env
                .state
                .hls_service
                .session_snapshots()
                .await
                .iter()
                .any(|snapshot| snapshot.session_id == session_id);
            if res.status() == StatusCode::NOT_FOUND && !alive {
                break;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "stalled producer was not reaped while the reader kept polling"
            );
            tokio::time::sleep(tokio::time::Duration::from_millis(100)).await;
        }
        env.wait_for_cache_empty().await;
    }

    #[tokio::test]
    async fn hdr_startup_fallback_rekeys_for_sdr_attach() {
        use mariner_core::services::{HlsSessionOptions, HlsSessionOwner};
        use mariner_core::{
            ItemId, LadderEncoder, Mechanism, OutputCodec, ProbedTechnicalInfo,
            ladder_encoder_for_mechanism, models::technical_info::store_probe_result,
        };

        let Some(env) = hls_test_env(false, 2).await else {
            return;
        };
        let item_id = ItemId::parse_str(&env.item_id).expect("item id");
        let probe = ProbedTechnicalInfo {
            container: Some("mov,mp4".into()),
            video_codec: Some("h264".into()),
            video_pix_fmt: Some("yuv420p10le".into()),
            color_transfer: Some("smpte2084".into()),
            color_primaries: Some("bt2020".into()),
            color_space: Some("bt2020nc".into()),
            color_range: Some("tv".into()),
            audio_codec: Some("aac".into()),
            audio_channels: Some(2),
            resolution_width: Some(1280),
            resolution_height: Some(720),
            duration_seconds: Some(2.0),
            ..ProbedTechnicalInfo::default()
        };
        store_probe_result(&env.db.pool, &env.db.handle, item_id.clone(), &probe)
            .await
            .expect("store HDR probe");

        let broken = LadderEncoder {
            name: "missing_hevc_encoder",
            ..ladder_encoder_for_mechanism(Mechanism::Nvenc, 0, OutputCodec::Hevc)
                .expect("NVENC HEVC encoder descriptor")
        };
        let service = env.state.hls_service.clone().with_hdr_encoder(Some(broken));
        let token = "post-fallback-token";
        let owner = HlsSessionOwner::Guest {
            token: token.to_owned(),
            library_id: env.library_id.clone(),
        };

        let (hdr_info, _) = service
            .start_session(
                &env.db.pool,
                item_id.clone(),
                &env.input,
                None,
                owner.clone(),
                HlsSessionOptions {
                    hdr: true,
                    ..Default::default()
                },
            )
            .await
            .expect("HDR request falls back to SDR");
        assert_eq!(hdr_info.delivered_mode, "sdr_tone_mapped");

        let (sdr_info, _) = service
            .start_session(
                &env.db.pool,
                item_id,
                &env.input,
                None,
                owner,
                HlsSessionOptions {
                    hdr: false,
                    ..Default::default()
                },
            )
            .await
            .expect("SDR request attaches to the re-keyed fallback");
        assert_eq!(
            sdr_info.session_id, hdr_info.session_id,
            "a post-fallback SDR request must attach to the same producer"
        );

        let _ = service.end_guest_session(&hdr_info.session_id, token).await;
    }
}
