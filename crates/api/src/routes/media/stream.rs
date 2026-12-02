//! Direct-play, remux (Direct Stream), and transcode streaming endpoints.
//!
//! `GET /api/v1/items/:id/stream` serves media file bytes with full HTTP
//! `Range` (RFC 7233) support for direct play, plus optional software
//! transcoding when the client sends a target profile the source can't
//! satisfy directly. Between the two sits the remux path: when the source's
//! codecs are browser-playable but its container isn't (e.g. h264/aac in
//! matroska), the file is stream-copied (`-c copy`) into a cached fMP4 — no
//! re-encode — and served through the same Range machinery.
//!
//! # Query parameters
//!
//! All optional. When absent, the handler direct-plays.
//! When present, they activate the capability-decision layer:
//!
//! - `container` — target container, e.g. "mp4"
//! - `video_codec` — target video codec, e.g. "h264"
//! - `audio_codec` — target audio codec, e.g. "aac"
//! - `start_seconds` — remux only: the playhead to anchor the remux at
//!   (resume / far-seek, WI-5 v2). The job fast-seeks there, so playback
//!   starts at the target with no catch-up block; the cache key includes it.
//!
//! HEAD is supported for content-length probes. For the remux path it also
//! reports the serving state the player polls: a growing job responds without
//! Content-Length (`Accept-Ranges: none`); a finalized fMP4 responds with the
//! real Content-Length (`Accept-Ranges: bytes`). A GET on a growing job
//! streams the partial file as a chunked 200 — the stream-then-finalize
//! contract (WI-5 v2): the same URL flips to Range serving the moment the
//! job's `.done` marker appears.

use crate::routes::content_disposition;
use axum::Router;
use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, Method, StatusCode, header};
use axum::response::Response;
use mariner_core::ItemId;
use mariner_core::events::{EventBus, StreamStarted};
use mariner_core::parental::ContentRestriction;
use mariner_core::services::{
    ByteRange, MediaServePlan, ParseRangeResult, PlaybackService, PlaybackSessionOptions,
    RemuxService, ServingRequest, StreamMetadata, StreamService, TranscodeProfile,
    TranscodeService,
};
use serde::Deserialize;
use std::path::Path as StdPath;
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio_util::io::ReaderStream;

use crate::error::ApiError;
use crate::middleware::AuthUser;

/// Response header that tells the player's remux finalize poll a transcode
/// FALLBACK was served — protocol-identical to a growing remux (chunked 200,
/// `Accept-Ranges: none`), but never finalizing. The poll stops and re-enables
/// seeking on this signal instead of waiting forever (M3).
pub(crate) const SERVE_MODE_HEADER: &str = "x-mariner-serve-mode";

/// Register the streaming routes under `/api/v1`.
pub fn router() -> Router<crate::AppState> {
    Router::new().route(
        "/api/v1/items/:id/stream",
        axum::routing::get(stream_item).head(stream_item),
    )
}

/// Optional transcode profile from query parameters.
#[derive(Debug, Deserialize, Default)]
pub struct TranscodeQuery {
    container: Option<String>,
    video_codec: Option<String>,
    audio_codec: Option<String>,
    /// Remux-only (WI-5 v2): the playhead to anchor the remux at — the job
    /// fast-seeks there so playback starts at the resume/far-seek target.
    /// Ignored for direct play and transcode.
    start_seconds: Option<f64>,
}

impl TranscodeQuery {
    fn into_profile(self) -> Option<TranscodeProfile> {
        let container = self.container?;
        if container.is_empty() {
            return None;
        }
        Some(TranscodeProfile {
            container,
            video_codec: self.video_codec.filter(|v| !v.is_empty()),
            audio_codec: self.audio_codec.filter(|v| !v.is_empty()),
        })
    }
}

/// Serve a media file — direct play, remux, or transcode based on client profile.
///
/// Supports HTTP `Range` (RFC 7233) for direct play and remux. Optional query
/// parameters (`container`, `video_codec`, `audio_codec`) trigger the
/// capability-decision layer.
#[utoipa::path(
    get,
    path = "/api/v1/items/{id}/stream",
    params(
        ("id" = String, Path, description = "Media item ID"),
        ("container" = Option<String>, Query, description = "Target container (e.g. mp4)"),
        ("video_codec" = Option<String>, Query, description = "Target video codec (e.g. h264)"),
        ("audio_codec" = Option<String>, Query, description = "Target audio codec (e.g. aac)"),
        ("start_seconds" = Option<f64>, Query, description = "Remux only: the playhead to anchor the remux at (resume/far-seek). Omitted or 0 = from the start.")
    ),
    responses(
        (status = 200, description = "Full file served (direct play or remux)"),
        (status = 206, description = "Partial content (Range request)"),
        (status = 401, description = "Authentication required"),
        (status = 404, description = "Item not found or file missing"),
        (status = 416, description = "Range not satisfiable"),
        (status = 422, description = "Item not viewable due to content restriction"),
        (status = 500, description = "Internal server error")
    ),
    tag = "streaming"
)]
// Axum extractor parameters — the framework calls this exact signature; a
// params struct would need manual `FromRequestParts` plumbing for no caller
// benefit.
#[allow(clippy::too_many_arguments)]
pub async fn stream_item(
    State(stream): State<StreamService>,
    State(transcode): State<TranscodeService>,
    State(remux): State<RemuxService>,
    State(playback): State<PlaybackService>,
    State(events): State<EventBus>,
    auth: AuthUser,
    Path(id): Path<String>,
    method: Method,
    headers: HeaderMap,
    Query(query): Query<TranscodeQuery>,
) -> Result<Response, ApiError> {
    let item_id = ItemId::parse_str(&id)?;
    let range_value = headers.get(header::RANGE).and_then(|v| v.to_str().ok());
    let restriction = ContentRestriction::for_session(
        auth.is_admin(),
        auth.profile.max_content_rating.as_deref(),
        auth.pin_override_active,
    );

    let meta: StreamMetadata = stream
        .resolve_metadata(
            item_id.clone(),
            restriction.as_ref(),
            Some((&auth.id(), auth.is_admin())),
        )
        .await?;

    // Create the playback session and publish the stream event only for GET
    // (HEAD is a probe). The row is minted with the anchor when the request
    // carries one (resume/far-seek); a plain GET mints at 0 and the player's
    // 10 s position saves keep it fresh. `PlaybackService::start_session`
    // dedups repeated GETs within a short window (sonic M7: a seek must not
    // re-serialize a write through the WriteActor or re-publish StreamStarted).
    if method == Method::GET {
        let position_seconds = query
            .start_seconds
            .filter(|s| s.is_finite() && *s >= 0.0)
            .unwrap_or(0.0);
        let _session = playback
            .start_session(
                auth.id(),
                item_id.clone(),
                PlaybackSessionOptions {
                    position_seconds,
                    duration_seconds: meta.duration_seconds,
                },
                auth.is_admin(),
                restriction.as_ref(),
            )
            .await?;

        let _ = events
            .publish(&StreamStarted {
                user_id: auth.id(),
                item_id: item_id.clone(),
                position_seconds,
            })
            .await;
    }

    serve_media(
        &transcode,
        &remux,
        item_id,
        meta,
        range_value,
        query,
        method,
        true,
    )
    .await
}

/// Serve already-resolved media bytes — shared by the authenticated stream
/// route and the guest share stream route.
///
/// The DECISION (direct play / remux / transcode, growing vs complete, probe
/// vs build, failure fallbacks) lives in the core service
///  this function only maps the
/// returned [`MediaServePlan`] to HTTP — headers, Range responses, and body
/// streaming (the transport mechanics, which the core layer rules keep out of
/// `core` —).
///
/// The caller is responsible for authorizing access to `item_id` *before*
/// calling this: the authenticated route enforces parental restrictions via
/// `resolve_metadata`'s restriction, the guest route scope-checks the share
/// token first. No playback session or `StreamStarted` event is created here
/// — the authenticated route owns those (guests never create playback state).
// Axum extractor parameters — a params struct would need manual
// `FromRequestParts` plumbing for no caller benefit (acknowledges the
// ergonomics wart and accepts it here; same as `stream_item`).
#[allow(clippy::too_many_arguments)]
pub(crate) async fn serve_media(
    transcode: &TranscodeService,
    remux: &RemuxService,
    item_id: ItemId,
    meta: StreamMetadata,
    range_value: Option<&str>,
    query: TranscodeQuery,
    method: Method,
    may_build: bool,
) -> Result<Response, ApiError> {
    let file_meta = match tokio::fs::metadata(&meta.file_path).await {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return not_found_response("file not found on disk");
        }
        Err(e) => {
            tracing::error!(path = %meta.file_path, error = %e, "failed to stat media file");
            return Err(ApiError::Internal(format!("failed to stat file: {e}")));
        }
    };
    let file_size = file_meta.len();
    // The remux cache key encodes the source identity; a file modified in
    // place (same size, new content) would otherwise reuse a stale remux.
    let mtime_secs = file_meta
        .modified()
        .ok()
        .and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    // `Option<f64>` is Copy, so this survives the `into_profile` move below.
    let start_seconds = query.start_seconds;
    let profile = query.into_profile();

    // The remux-only anchor (WI-5 v2) — input validation is the handler's job
    //  a non-finite/negative value is a client error, a huge value
    // is clamped so ffmpeg's `-ss` stays sane (same policy as the HLS route).
    // Only requests carrying a profile can reach the remux path, so only they
    // are validated; a profile-less request ignores the parameter.
    const MAX_REMUX_START_SECONDS: f64 = 10.0 * 365.25 * 24.0 * 3600.0;
    let start_seconds = match start_seconds {
        Some(s) if s.is_finite() && s >= 0.0 => s.min(MAX_REMUX_START_SECONDS),
        Some(_) if profile.is_some() => {
            return Err(ApiError::UnprocessableEntity(
                "start_seconds must be a non-negative number".into(),
            ));
        }
        _ => 0.0,
    };

    // The decision's probe input (unprobed / fetch failure → the decision
    // falls back to direct play — the safe default). Threaded through
    // `resolve_metadata` so the row is fetched once per request, not twice
    // (sonic L8).
    let tech_info = meta.tech_info.as_ref();

    let plan = StreamService::serving_plan(ServingRequest {
        item_id: &item_id,
        meta: &meta,
        profile: profile.as_ref(),
        tech_info,
        source_size: file_size,
        source_mtime_secs: mtime_secs,
        start_seconds,
        probe: method == Method::HEAD,
        may_build,
        remux,
    })
    .await;

    match plan {
        MediaServePlan::Direct => {
            let file = match tokio::fs::File::open(&meta.file_path).await {
                Ok(f) => f,
                Err(e) => {
                    tracing::error!(path = %meta.file_path, error = %e, "failed to open media file");
                    return Err(ApiError::Internal(format!("failed to open file: {e}")));
                }
            };
            let filename = StdPath::new(&meta.file_path)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("stream");
            build_file_response(
                file,
                file_size,
                &meta.content_type,
                filename,
                range_value,
                method,
            )
            .await
        }
        MediaServePlan::RemuxComplete { path } => {
            // Only reachable through the decision's remux path, which requires
            // a profile — the content-type mapping needs it.
            let Some(profile) = profile.as_ref() else {
                return Err(ApiError::Internal(
                    "remux plan implies a profile (invariant broken)".into(),
                ));
            };
            let remux_size = match tokio::fs::metadata(&path).await {
                Ok(m) => m.len(),
                Err(e) => {
                    tracing::error!(path = %path.display(), error = %e, "failed to stat remuxed file");
                    return Err(ApiError::Internal(format!(
                        "failed to stat remuxed file: {e}"
                    )));
                }
            };
            let file = match tokio::fs::File::open(&path).await {
                Ok(f) => f,
                Err(e) => {
                    tracing::error!(path = %path.display(), error = %e, "failed to open remuxed file");
                    return Err(ApiError::Internal(format!(
                        "failed to open remuxed file: {e}"
                    )));
                }
            };
            let filename = remux_filename(&meta.file_path);
            build_file_response(
                file,
                remux_size,
                TranscodeService::content_type_for(profile),
                &filename,
                range_value,
                method,
            )
            .await
        }
        MediaServePlan::RemuxGrowing { handle } => {
            let Some(profile) = profile.as_ref() else {
                return Err(ApiError::Internal(
                    "remux plan implies a profile (invariant broken)".into(),
                ));
            };
            // A GET streams the growing file (chunked, no Range); a HEAD on
            // an unbuilt target sends header-only (`Accept-Ranges: none` — the
            // player's finalize poll). The decision never spawns on a probe,
            // so `handle` is only present for a real GET.
            let body = match (method, handle) {
                (Method::GET, Some(handle)) => Body::from_stream(handle.into_stream()),
                _ => Body::empty(),
            };
            let filename = remux_filename(&meta.file_path);
            Response::builder()
                .status(StatusCode::OK)
                .header(
                    header::CONTENT_TYPE,
                    TranscodeService::content_type_for(profile),
                )
                .header(header::ACCEPT_RANGES, "none")
                .header(
                    header::CONTENT_DISPOSITION,
                    content_disposition("inline", &filename),
                )
                .body(body)
                .map_err(|e| ApiError::Internal(format!("failed to build response: {e}")))
        }
        MediaServePlan::Transcode { profile } => {
            build_transcode_response(transcode, &meta, &profile, method, start_seconds).await
        }
    }
}

/// Build the Range-aware response for an already-open file — the shared shape
/// of direct play and finalized-remux serving (200 / 206 / 416 per the Range
/// header). Pure HTTP mechanics.
async fn build_file_response(
    file: tokio::fs::File,
    file_size: u64,
    content_type: &str,
    filename: &str,
    range_value: Option<&str>,
    method: Method,
) -> Result<Response, ApiError> {
    match StreamService::parse_range(range_value, file_size) {
        ParseRangeResult::Full => {
            build_full_response(file, file_size, content_type, filename, method).await
        }
        ParseRangeResult::Partial(range) => {
            build_partial_response(file, range, file_size, content_type, filename, method).await
        }
        ParseRangeResult::Unsatisfiable => Ok(build_unsatisfiable_response(file_size)?),
    }
}

/// Content-Disposition name for a remuxed file: the source stem + `.mp4` (the
/// served bytes ARE mp4 — a stale extension would mislabel a "save as").
fn remux_filename(source_path: &str) -> String {
    StdPath::new(source_path)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("stream")
        .to_owned()
        + ".mp4"
}

/// Spawn ffmpeg and stream its stdout as the HTTP response body.
///
/// Returns 200 with chunked transfer encoding. No Content-Length (output
/// size is unknown). No Range support in v1. `start_seconds` fast-seeks the
/// input so an anchored session (WI-5 v2 remux fallback) resumes at the
/// playhead instead of from 0. The response carries
/// `X-Mariner-Serve-Mode: transcode` so the player's remux finalize poll can
/// tell a real transcode fallback from a still-growing remux (M3).
async fn build_transcode_response(
    service: &TranscodeService,
    meta: &StreamMetadata,
    profile: &TranscodeProfile,
    method: Method,
    start_seconds: f64,
) -> Result<Response, ApiError> {
    let content_type = TranscodeService::content_type_for(profile);
    let filename = StdPath::new(&meta.file_path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("stream");

    let body = if method == Method::HEAD {
        Body::empty()
    } else {
        let input = StdPath::new(&meta.file_path);
        let mut session = service
            .start_transcode(
                input,
                profile,
                start_seconds,
                meta.tech_info.as_ref().and_then(|t| t.audio_channels),
            )
            .await?;
        let stdout = session
            .take_stdout()
            .map_err(|e| ApiError::Internal(format!("failed to take transcode stdout: {e}")))?;
        let stream = TranscodeBodyStream::new(session, stdout);
        Body::from_stream(stream)
    };

    let response = Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, content_type)
        .header(header::ACCEPT_RANGES, "none")
        .header(SERVE_MODE_HEADER, "transcode")
        .header(
            header::CONTENT_DISPOSITION,
            content_disposition("inline", filename),
        )
        .body(body)
        .map_err(|e| ApiError::Internal(format!("failed to build response: {e}")))?;

    Ok(response)
}

/// A stream that holds a [`mariner_core::TranscodeSession`]
/// alive while its stdout is being read. When the stream is dropped
/// (client disconnects or the stream finishes), the session is dropped
/// and the child process is killed.
struct TranscodeBodyStream {
    _session: mariner_core::TranscodeSession,
    inner: ReaderStream<tokio::process::ChildStdout>,
}

impl TranscodeBodyStream {
    fn new(session: mariner_core::TranscodeSession, stdout: tokio::process::ChildStdout) -> Self {
        Self {
            _session: session,
            inner: ReaderStream::with_capacity(stdout, 64 * 1024),
        }
    }
}

impl futures::Stream for TranscodeBodyStream {
    type Item = Result<bytes::Bytes, std::io::Error>;

    fn poll_next(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        std::pin::Pin::new(&mut self.inner).poll_next(cx)
    }
}

async fn build_full_response(
    file: tokio::fs::File,
    file_size: u64,
    content_type: &str,
    filename: &str,
    method: Method,
) -> Result<Response, ApiError> {
    let body = if method == Method::HEAD {
        Body::empty()
    } else {
        // 64 KiB chunks — the tokio-util default (8 KiB) would turn a 2 GB
        // movie into ~262k read syscalls instead of ~32k.
        let stream = ReaderStream::with_capacity(file, 64 * 1024);
        Body::from_stream(stream)
    };

    let response = Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, content_type)
        .header(header::CONTENT_LENGTH, file_size.to_string())
        .header(header::ACCEPT_RANGES, "bytes")
        .header(
            header::CONTENT_DISPOSITION,
            content_disposition("inline", filename),
        )
        .body(body)
        .map_err(|e| ApiError::Internal(format!("failed to build response: {e}")))?;

    Ok(response)
}

async fn build_partial_response(
    mut file: tokio::fs::File,
    range: ByteRange,
    file_size: u64,
    content_type: &str,
    filename: &str,
    method: Method,
) -> Result<Response, ApiError> {
    let length = range.end - range.start + 1;

    let body = if method == Method::HEAD {
        Body::empty()
    } else {
        file.seek(std::io::SeekFrom::Start(range.start))
            .await
            .map_err(|e| ApiError::Internal(format!("failed to seek file: {e}")))?;

        let limited = file.take(length);
        let stream = ReaderStream::with_capacity(limited, 64 * 1024);
        Body::from_stream(stream)
    };

    let response = Response::builder()
        .status(StatusCode::PARTIAL_CONTENT)
        .header(header::CONTENT_TYPE, content_type)
        .header(header::CONTENT_LENGTH, length.to_string())
        .header(
            header::CONTENT_RANGE,
            format!("bytes {}-{}/{}", range.start, range.end, file_size),
        )
        .header(header::ACCEPT_RANGES, "bytes")
        .header(
            header::CONTENT_DISPOSITION,
            content_disposition("inline", filename),
        )
        .body(body)
        .map_err(|e| ApiError::Internal(format!("failed to build response: {e}")))?;

    Ok(response)
}

fn build_unsatisfiable_response(file_size: u64) -> Result<Response, ApiError> {
    Response::builder()
        .status(StatusCode::RANGE_NOT_SATISFIABLE)
        .header(header::CONTENT_RANGE, format!("bytes */{file_size}"))
        .body(Body::empty())
        .map_err(|e| ApiError::Internal(format!("failed to build response: {e}")))
}

fn not_found_response(message: &str) -> Result<Response, ApiError> {
    let body = serde_json::json!({
        "code": "not_found",
        "message": message,
    });
    let body = serde_json::to_vec(&body)
        .map_err(|e| ApiError::Internal(format!("failed to serialize 404 body: {e}")))?;
    Response::builder()
        .status(StatusCode::NOT_FOUND)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body))
        .map_err(|e| ApiError::Internal(format!("failed to build response: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::Request;
    use axum::http::header::RANGE;
    use mariner_core::LibraryType;
    use mariner_core::NewMediaItem;
    use mariner_core::test_support;
    use tower::ServiceExt;

    async fn test_app() -> (
        axum::Router,
        ItemId,
        String,
        tempfile::TempDir,
        test_support::TestDb,
    ) {
        let db = test_support::test_db().await;
        let dir = tempfile::tempdir().expect("tempdir");

        let lib = test_support::seed_library(&db.handle, "test-lib", LibraryType::Movie, "").await;

        let file_path = dir.path().join("test.mp4");
        let content: Vec<u8> = (0..1024u32).map(|i| (i % 256) as u8).collect();
        std::fs::write(&file_path, &content).expect("write test file");

        let item = NewMediaItem::builder()
            .library_id(lib.id)
            .path(file_path.to_string_lossy().to_string())
            .size(1024)
            .mtime(1)
            .created_at(1)
            .updated_at(1)
            .build()
            .expect("build NewMediaItem");

        let item = mariner_core::models::media_item::insert(&db.handle, &item)
            .await
            .expect("insert item");

        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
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

        (app, item.id, token, dir, db)
    }

    /// These transcode tests spawn real `ffmpeg`; on runners without it the
    /// transcode fails (HTTP 500) even though the handler logic is fine.
    /// Mirror `hls.rs`: probe `ffmpeg` once and skip when it's not on PATH.
    async fn ffmpeg_available() -> bool {
        tokio::process::Command::new("ffmpeg")
            .arg("-version")
            .output()
            .await
            .map(|o| o.status.success())
            .unwrap_or(false)
    }
    #[tokio::test]
    async fn full_file_200_with_content_length() {
        let (app, item_id, token, _dir, _db) = test_app().await;
        let response = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/items/{item_id}/stream"))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers().get(header::CONTENT_LENGTH).unwrap(),
            "1024"
        );
    }

    #[tokio::test]
    async fn range_206_with_content_range() {
        let (app, item_id, token, _dir, _db) = test_app().await;
        let response = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/items/{item_id}/stream"))
                    .header(RANGE, "bytes=0-511")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
    }

    #[tokio::test]
    async fn out_of_bounds_range_416() {
        let (app, item_id, token, _dir, _db) = test_app().await;
        let response = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/items/{item_id}/stream"))
                    .header(RANGE, "bytes=2000-")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::RANGE_NOT_SATISFIABLE);
    }

    #[tokio::test]
    async fn head_request_returns_headers_no_body() {
        let (app, item_id, token, _dir, _db) = test_app().await;
        let response = app
            .oneshot(
                Request::builder()
                    .method("HEAD")
                    .uri(format!("/api/v1/items/{item_id}/stream"))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers().get(header::CONTENT_LENGTH).unwrap(),
            "1024"
        );
    }

    #[tokio::test]
    async fn missing_item_404() {
        let db = test_support::test_db().await;
        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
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
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/items/00000000-0000-4000-8000-000000000000/stream")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn open_ended_range_206() {
        let (app, item_id, token, _dir, _db) = test_app().await;
        let response = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/items/{item_id}/stream"))
                    .header(RANGE, "bytes=512-")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
    }

    #[tokio::test]
    async fn suffix_range_206() {
        let (app, item_id, token, _dir, _db) = test_app().await;
        let response = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/items/{item_id}/stream"))
                    .header(RANGE, "bytes=-256")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
    }

    #[tokio::test]
    async fn no_profile_direct_plays() {
        let (app, item_id, token, _dir, _db) = test_app().await;
        let response = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/items/{item_id}/stream"))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        // Direct play: has Content-Length
        assert!(response.headers().get(header::CONTENT_LENGTH).is_some());
    }

    #[tokio::test]
    async fn compatible_profile_direct_plays() {
        let (app, item_id, token, _dir, _db) = test_app().await;
        // Source is.mp4 with h264+aac (probe data not seeded, so this tests
        // the "no probe data → direct play" fallback).
        let response = app
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/api/v1/items/{item_id}/stream?container=mp4&video_codec=h264&audio_codec=aac"
                    ))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        // No probe data → direct play (safe fallback)
        assert_eq!(response.status(), StatusCode::OK);
    }

    // ------------------------------------------------------------------
    // Remux (Direct Stream) —
    // ------------------------------------------------------------------

    /// A remux runner that copies the source file to the target (no ffmpeg
    /// needed) — the route-level stand-in for the real subprocess.
    #[derive(Debug, Default, Clone)]
    struct CopyRemuxRunner;

    #[async_trait::async_trait]
    impl mariner_core::services::RemuxRunner for CopyRemuxRunner {
        async fn remux(
            &self,
            input: &std::path::Path,
            output: &std::path::Path,
            _start_seconds: f64,
            _cancel: tokio_util::sync::CancellationToken,
        ) -> Result<(), mariner_core::services::RemuxRunError> {
            if let Some(parent) = output.parent() {
                std::fs::create_dir_all(parent).map_err(|e| {
                    mariner_core::services::RemuxRunError::SpawnError(e.to_string())
                })?;
            }
            std::fs::copy(input, output)
                .map(|_| ())
                .map_err(|e| mariner_core::services::RemuxRunError::SpawnError(e.to_string()))
        }
    }

    /// A remux runner that blocks until released (with a partial file on
    /// disk) — the deterministic growing-phase stand-in. `started` is a
    /// lossless channel (a Notify could be missed by a late awaiter); once
    /// the test receives it, the runner is guaranteed to be waiting on
    /// `release`, so the Notify ordering is safe.
    #[derive(Clone)]
    struct GatedRemuxRunner {
        started: tokio::sync::mpsc::Sender<()>,
        release: std::sync::Arc<tokio::sync::Notify>,
    }

    #[async_trait::async_trait]
    impl mariner_core::services::RemuxRunner for GatedRemuxRunner {
        async fn remux(
            &self,
            _input: &std::path::Path,
            output: &std::path::Path,
            _start_seconds: f64,
            _cancel: tokio_util::sync::CancellationToken,
        ) -> Result<(), mariner_core::services::RemuxRunError> {
            if let Some(parent) = output.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            std::fs::write(output, b"growing-fmp4-bytes").expect("write partial");
            let _ = self.started.send(()).await;
            self.release.notified().await;
            Ok(())
        }
    }

    /// Seed an mkv item with h264/aac probe data and a state whose remux
    /// service uses the copy runner. Returns (state, item_id, token, remux_dir,
    /// media_dir).
    async fn remux_test_state(
        db: &test_support::TestDb,
        content: &[u8],
    ) -> (
        crate::AppState,
        ItemId,
        String,
        tempfile::TempDir,
        tempfile::TempDir,
    ) {
        remux_test_state_with_runner(db, content, std::sync::Arc::new(CopyRemuxRunner)).await
    }

    /// [`remux_test_state`] with an injected runner (the growing-phase and
    /// failure tests inject their own).
    async fn remux_test_state_with_runner(
        db: &test_support::TestDb,
        content: &[u8],
        runner: std::sync::Arc<dyn mariner_core::services::RemuxRunner>,
    ) -> (
        crate::AppState,
        ItemId,
        String,
        tempfile::TempDir,
        tempfile::TempDir,
    ) {
        let dir = tempfile::tempdir().expect("media tempdir");
        let remux_dir = tempfile::tempdir().expect("remux tempdir");
        let file_path = dir.path().join("movie.mkv");
        std::fs::write(&file_path, content).expect("write source file");

        let lib = test_support::seed_library(&db.handle, "remux-lib", LibraryType::Movie, "").await;
        let item = NewMediaItem::builder()
            .library_id(lib.id)
            .path(file_path.to_string_lossy().to_string())
            .size(content.len() as i64)
            .mtime(1)
            .created_at(1)
            .updated_at(1)
            .build()
            .expect("build item");
        let item = mariner_core::models::media_item::insert(&db.handle, &item)
            .await
            .expect("insert item");

        // mkv container + browser-playable codecs → the remux candidate.
        let probe = mariner_core::ProbedTechnicalInfo {
            container: Some("matroska,webm".into()),
            video_codec: Some("h264".into()),
            audio_codec: Some("aac".into()),
            resolution_width: Some(1920),
            resolution_height: Some(1080),
            duration_seconds: Some(120.0),
            ..mariner_core::ProbedTechnicalInfo::default()
        };
        mariner_core::models::technical_info::store_probe_result(
            &db.pool,
            &db.handle,
            item.id.clone(),
            &probe,
        )
        .await
        .expect("store probe");

        let state = crate::AppState::new(db.pool.clone(), None)
            .with_write_actor_all(&db.handle)
            .with_remux(mariner_core::services::RemuxService::with_runner(
                runner,
                remux_dir.path().to_path_buf(),
                2,
                3600,
            ));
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
        (state, item.id, token, remux_dir, dir)
    }

    #[tokio::test]
    async fn remuxable_profile_serves_remuxed_mp4_with_range() {
        let db = test_support::test_db().await;
        let content: Vec<u8> = (0..2048u32).map(|i| (i % 256) as u8).collect();
        let (state, item_id, token, _remux_dir, dir) = remux_test_state(&db, &content).await;

        // Pre-seed the cache (file +.done marker) so the request is
        // deterministically a finalized hit — the route keys off the REAL
        // file mtime (serve_media stats the disk file).
        let remux = state.remux_service.clone();
        let mtime = std::fs::metadata(dir.path().join("movie.mkv"))
            .expect("source meta")
            .modified()
            .expect("source mtime")
            .duration_since(std::time::UNIX_EPOCH)
            .expect("epoch")
            .as_secs() as i64;
        let target = remux.remux_path(&item_id, content.len() as u64, mtime, 0.0);
        std::fs::create_dir_all(target.parent().expect("parent")).expect("cache dir");
        std::fs::write(&target, &content).expect("seed remuxed file");
        std::fs::write(
            mariner_core::services::RemuxService::done_marker_for(&target),
            b"",
        )
        .expect("seed marker");

        let app = crate::create_router(state, Vec::new());

        // A remuxable profile request → the remux path serves the cached fMP4.
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/api/v1/items/{item_id}/stream?container=mp4&video_codec=h264&audio_codec=aac"
                    ))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers().get(header::CONTENT_TYPE).unwrap(),
            "video/mp4"
        );
        assert_eq!(
            response
                .headers()
                .get(header::CONTENT_LENGTH)
                .unwrap()
                .to_str()
                .unwrap(),
            content.len().to_string()
        );
        assert_eq!(
            response.headers().get(header::ACCEPT_RANGES).unwrap(),
            "bytes"
        );

        // Range requests work on the cached fMP4 (seekable over HTTP).
        let response = app
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/api/v1/items/{item_id}/stream?container=mp4&video_codec=h264&audio_codec=aac"
                    ))
                    .header(RANGE, "bytes=100-199")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(
            response
                .headers()
                .get(header::CONTENT_RANGE)
                .unwrap()
                .to_str()
                .unwrap(),
            format!("bytes 100-199/{}", content.len())
        );
    }

    #[tokio::test]
    async fn remux_head_probe_does_not_build_the_cache() {
        let db = test_support::test_db().await;
        let (state, item_id, token, remux_dir, _dir) = remux_test_state(&db, &[0u8; 1024]).await;
        let app = crate::create_router(state, Vec::new());

        // HEAD is the player's finalize poll — it must NOT spawn a remux.
        let response = app
            .oneshot(
                Request::builder()
                    .method("HEAD")
                    .uri(format!(
                        "/api/v1/items/{item_id}/stream?container=mp4&video_codec=h264&audio_codec=aac"
                    ))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers().get(header::CONTENT_TYPE).unwrap(),
            "video/mp4"
        );
        // Growing (nothing cached): no byte ranges — the player keeps polling
        // until the finalized state reports `Accept-Ranges: bytes` (axum still
        // emits Content-Length: 0 for the empty probe body — that is expected,
        // NOT a cache hit, which is why the player keys on Accept-Ranges).
        assert_eq!(
            response.headers().get(header::ACCEPT_RANGES).unwrap(),
            "none"
        );
        assert!(
            std::fs::read_dir(remux_dir.path())
                .expect("remux dir")
                .next()
                .is_none(),
            "HEAD must not create the remux cache"
        );
    }

    #[tokio::test]
    async fn growing_remux_streams_the_partial_until_finalized() {
        let db = test_support::test_db().await;
        let (started_tx, mut started_rx) = tokio::sync::mpsc::channel(8);
        let release = std::sync::Arc::new(tokio::sync::Notify::new());
        let runner = std::sync::Arc::new(GatedRemuxRunner {
            started: started_tx,
            release: release.clone(),
        });
        let content = b"growing-fmp4-bytes";
        let (state, item_id, token, remux_dir, _dir) =
            remux_test_state_with_runner(&db, content, runner).await;
        let app = crate::create_router(state, Vec::new());

        // First GET spawns the job and serves the growing file chunked.
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/api/v1/items/{item_id}/stream?container=mp4&video_codec=h264&audio_codec=aac"
                    ))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers().get(header::CONTENT_TYPE).unwrap(),
            "video/mp4"
        );
        assert!(
            response.headers().get(header::CONTENT_LENGTH).is_none(),
            "growing GET must not report a Content-Length"
        );
        assert_eq!(
            response.headers().get(header::ACCEPT_RANGES).unwrap(),
            "none"
        );

        // The job has written its partial and is blocked — release it, then
        // the body streams the partial to the end.
        started_rx.recv().await.expect("job started");
        release.notify_waiters();
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("body");
        assert_eq!(&body[..], content);

        // The same URL is now finalized: HEAD reports the real length.
        let response = app
            .oneshot(
                Request::builder()
                    .method("HEAD")
                    .uri(format!(
                        "/api/v1/items/{item_id}/stream?container=mp4&video_codec=h264&audio_codec=aac"
                    ))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response
                .headers()
                .get(header::CONTENT_LENGTH)
                .unwrap()
                .to_str()
                .unwrap(),
            content.len().to_string()
        );
        assert_eq!(
            response.headers().get(header::ACCEPT_RANGES).unwrap(),
            "bytes"
        );
        assert!(
            std::fs::read_dir(remux_dir.path())
                .expect("remux dir")
                .next()
                .is_some(),
            "the job built the cache"
        );
    }

    #[tokio::test]
    async fn start_seconds_anchors_the_remux_cache_key() {
        let db = test_support::test_db().await;
        let content: Vec<u8> = (0..1024u32).map(|i| (i % 256) as u8).collect();
        let (state, item_id, token, _remux_dir, dir) = remux_test_state(&db, &content).await;
        let remux = state.remux_service.clone();

        // Pre-seed the ANCHORED cache entry (file + marker).
        let mtime = std::fs::metadata(dir.path().join("movie.mkv"))
            .expect("source meta")
            .modified()
            .expect("source mtime")
            .duration_since(std::time::UNIX_EPOCH)
            .expect("epoch")
            .as_secs() as i64;
        let anchored = remux.remux_path(&item_id, content.len() as u64, mtime, 42.0);
        std::fs::create_dir_all(anchored.parent().expect("parent")).expect("cache dir");
        std::fs::write(&anchored, &content).expect("seed anchored file");
        std::fs::write(
            mariner_core::services::RemuxService::done_marker_for(&anchored),
            b"",
        )
        .expect("seed marker");

        let app = crate::create_router(state, Vec::new());
        let uri = |anchor: &str| {
            format!(
                "/api/v1/items/{item_id}/stream?container=mp4&video_codec=h264&audio_codec=aac&start_seconds={anchor}"
            )
        };

        // The anchored request hits the pre-seeded entry (Range-able 200).
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(uri("42"))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response
                .headers()
                .get(header::CONTENT_LENGTH)
                .unwrap()
                .to_str()
                .unwrap(),
            content.len().to_string(),
            "the anchored cache hit serves the seeded file"
        );

        // The same source WITHOUT an anchor is a DIFFERENT cache entry — it
        // spawns a fresh job (growing) instead of reusing the anchored file.
        let response = app
            .oneshot(
                Request::builder()
                    .uri(uri("0"))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert!(
            response.headers().get(header::CONTENT_LENGTH).is_none(),
            "anchor 0 is a different key — must grow"
        );

        // Both entries coexist (the copy runner completes the 0-anchor job).
        let mut spins = 0;
        loop {
            if remux
                .is_complete(&remux.remux_path(&item_id, content.len() as u64, mtime, 0.0))
                .await
            {
                break;
            }
            assert!(spins < 10_000, "zero-anchor job never completed");
            tokio::time::sleep(std::time::Duration::from_millis(2)).await;
            spins += 1;
        }
    }

    #[tokio::test]
    async fn remux_failure_falls_back_to_transcode() {
        if !ffmpeg_available().await {
            eprintln!("skipping remux_failure_falls_back_to_transcode: ffmpeg not found");
            return;
        }
        let db = test_support::test_db().await;
        #[derive(Debug, Default, Clone)]
        struct FailingRemuxRunner {
            calls: std::sync::Arc<std::sync::atomic::AtomicUsize>,
        }
        #[async_trait::async_trait]
        impl mariner_core::services::RemuxRunner for FailingRemuxRunner {
            async fn remux(
                &self,
                _input: &std::path::Path,
                _output: &std::path::Path,
                _start_seconds: f64,
                _cancel: tokio_util::sync::CancellationToken,
            ) -> Result<(), mariner_core::services::RemuxRunError> {
                self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                Err(mariner_core::services::RemuxRunError::RemuxFailed {
                    status: "exit status: 1".into(),
                    stderr: "boom".into(),
                })
            }
        }
        let runner = std::sync::Arc::new(FailingRemuxRunner {
            calls: std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)),
        });
        let (state, item_id, token, _remux_dir, dir) =
            remux_test_state_with_runner(&db, b"fake mkv", runner.clone()).await;
        let remux = state.remux_service.clone();
        let app = crate::create_router(state, Vec::new());
        let uri = format!(
            "/api/v1/items/{item_id}/stream?container=mp4&video_codec=h264&audio_codec=aac"
        );
        let cookie = format!("mariner_session={token}");
        let mtime = std::fs::metadata(dir.path().join("movie.mkv"))
            .expect("source meta")
            .modified()
            .expect("source mtime")
            .duration_since(std::time::UNIX_EPOCH)
            .expect("epoch")
            .as_secs() as i64;
        let target = remux.remux_path(&item_id, b"fake mkv".len() as u64, mtime, 0.0);

        // First request: the job is spawned and the growing stream serves the
        // (never-produced) partial — the response is still a playable 200.
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(&uri)
                    .header("cookie", &cookie)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers().get(header::CONTENT_TYPE).unwrap(),
            "video/mp4"
        );
        assert_eq!(
            response.headers().get(header::ACCEPT_RANGES).unwrap(),
            "none"
        );

        // The job fails asynchronously and leaves a `.failed` tombstone — the
        // NEXT request must NOT spawn another doomed job; it degrades to the
        // direct transcode stream.
        let mut spins = 0;
        loop {
            if remux.is_failed(&target).await {
                break;
            }
            assert!(spins < 10_000, "failure tombstone never appeared");
            tokio::time::sleep(std::time::Duration::from_millis(2)).await;
            spins += 1;
        }
        let response = app
            .oneshot(
                Request::builder()
                    .uri(&uri)
                    .header("cookie", &cookie)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers().get(header::CONTENT_TYPE).unwrap(),
            "video/mp4"
        );
        assert_eq!(
            response.headers().get(header::ACCEPT_RANGES).unwrap(),
            "none"
        );
        assert_eq!(
            runner.calls.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "the fallback must not re-spawn the failed remux"
        );
    }

    #[tokio::test]
    async fn incompatible_profile_transcodes() {
        if !ffmpeg_available().await {
            eprintln!("skipping incompatible_profile_transcodes: ffmpeg not found");
            return;
        }
        let db = test_support::test_db().await;
        let dir = tempfile::tempdir().expect("tempdir");

        // Seed a library + item with probe data showing mkv/h264/aac source.
        let lib =
            test_support::seed_library(&db.handle, "transcode-lib", LibraryType::Movie, "").await;

        let file_path = dir.path().join("test.mkv");
        std::fs::write(&file_path, b"fake media content for transcode test").expect("write file");

        let item = NewMediaItem::builder()
            .library_id(lib.id)
            .path(file_path.to_string_lossy().to_string())
            .size(37)
            .mtime(1)
            .created_at(1)
            .updated_at(1)
            .build()
            .expect("build item");

        let item = mariner_core::models::media_item::insert(&db.handle, &item)
            .await
            .expect("insert item");

        // Insert probe data: mkv container, h264, aac
        let probe = mariner_core::ProbedTechnicalInfo {
            container: Some("matroska,webm".into()),
            video_codec: Some("h264".into()),
            audio_codec: Some("aac".into()),
            resolution_width: Some(1920),
            resolution_height: Some(1080),
            duration_seconds: Some(120.0),
            ..mariner_core::ProbedTechnicalInfo::default()
        };
        mariner_core::models::technical_info::store_probe_result(
            &db.pool,
            &db.handle,
            item.id.clone(),
            &probe,
        )
        .await
        .expect("store probe");

        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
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

        // Profile wants webm+av1+opus — incompatible with mkv+h264+aac source.
        let response = app
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/api/v1/items/{}/stream?container=webm&video_codec=av1&audio_codec=opus",
                        item.id
                    ))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        // Transcode: 200 OK, chunked (no Content-Length), no Range support.
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers().get(header::CONTENT_TYPE).unwrap(),
            "video/webm"
        );
        assert_eq!(
            response.headers().get(header::ACCEPT_RANGES).unwrap(),
            "none"
        );
        // Content-Length must be absent for chunked transcode.
        assert!(response.headers().get(header::CONTENT_LENGTH).is_none());
    }

    #[tokio::test]
    async fn vp8_and_vp9_transcodes_return_422() {
        // The artifact has no software libvpx and the direct path has no
        // hardware VP8/VP9 mapping. The rejection must be a 422, not a spawn 500.
        let db = test_support::test_db().await;
        let dir = tempfile::tempdir().expect("tempdir");
        let lib =
            test_support::seed_library(&db.handle, "vp9-reject-lib", LibraryType::Movie, "").await;

        let file_path = dir.path().join("test.mkv");
        std::fs::write(&file_path, b"fake media content").expect("write file");

        let item = NewMediaItem::builder()
            .library_id(lib.id)
            .path(file_path.to_string_lossy().to_string())
            .size(37)
            .mtime(1)
            .created_at(1)
            .updated_at(1)
            .build()
            .expect("build item");
        let item = mariner_core::models::media_item::insert(&db.handle, &item)
            .await
            .expect("insert item");

        let probe = mariner_core::ProbedTechnicalInfo {
            container: Some("matroska,webm".into()),
            video_codec: Some("h264".into()),
            audio_codec: Some("aac".into()),
            resolution_width: Some(1920),
            resolution_height: Some(1080),
            duration_seconds: Some(120.0),
            ..mariner_core::ProbedTechnicalInfo::default()
        };
        mariner_core::models::technical_info::store_probe_result(
            &db.pool,
            &db.handle,
            item.id.clone(),
            &probe,
        )
        .await
        .expect("store probe");

        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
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

        for codec in ["vp9", "vp8"] {
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(format!(
                            "/api/v1/items/{}/stream?container=webm&video_codec={codec}&audio_codec=opus",
                            item.id
                        ))
                        .header("cookie", format!("mariner_session={token}"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();

            assert_eq!(
                response.status(),
                StatusCode::UNPROCESSABLE_ENTITY,
                "{codec} is unsupported by this artifact and must be a 422, not a 500"
            );
        }
    }

    #[tokio::test]
    async fn transcode_creates_playback_session() {
        if !ffmpeg_available().await {
            eprintln!("skipping transcode_creates_playback_session: ffmpeg not found");
            return;
        }
        let db = test_support::test_db().await;
        let dir = tempfile::tempdir().expect("tempdir");
        let file_path = dir.path().join("session_transcode.mkv");
        std::fs::write(&file_path, b"session transcode content").expect("write file");

        let lib = test_support::seed_library(&db.handle, "ts-lib", LibraryType::Movie, "").await;

        let item = NewMediaItem::builder()
            .library_id(lib.id)
            .path(file_path.to_string_lossy().to_string())
            .size(23)
            .mtime(1)
            .created_at(1)
            .updated_at(1)
            .build()
            .expect("build item");

        let item = mariner_core::models::media_item::insert(&db.handle, &item)
            .await
            .expect("insert item");

        // Insert incompatible probe data to force transcode.
        let probe = mariner_core::ProbedTechnicalInfo {
            container: Some("matroska,webm".into()),
            video_codec: Some("h264".into()),
            audio_codec: Some("aac".into()),
            resolution_width: Some(1920),
            resolution_height: Some(1080),
            duration_seconds: Some(120.0),
            ..mariner_core::ProbedTechnicalInfo::default()
        };
        mariner_core::models::technical_info::store_probe_result(
            &db.pool,
            &db.handle,
            item.id.clone(),
            &probe,
        )
        .await
        .expect("store probe");

        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
        let user = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .expect("register admin");
        let token = state
            .auth_service
            .create_session(user.id.clone())
            .await
            .expect("create session");
        let app = crate::create_router(state, Vec::new());

        let response = app
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/api/v1/items/{}/stream?container=webm&video_codec=av1&audio_codec=opus",
                        item.id
                    ))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);

        let state_row =
            mariner_core::models::playback_state::find_by_user_and_item(&db.pool, user.id, item.id)
                .await
                .expect("find playback state")
                .expect("playback state should exist");

        assert_eq!(state_row.position_seconds, 0.0);
        assert!(!state_row.completed);
    }

    #[tokio::test]
    async fn transcode_head_returns_headers_no_body() {
        if !ffmpeg_available().await {
            eprintln!("skipping transcode_head_returns_headers_no_body: ffmpeg not found");
            return;
        }
        let db = test_support::test_db().await;
        let dir = tempfile::tempdir().expect("tempdir");
        let file_path = dir.path().join("head_transcode.mkv");
        std::fs::write(&file_path, b"head transcode test").expect("write file");

        let lib = test_support::seed_library(&db.handle, "ht-lib", LibraryType::Movie, "").await;

        let item = NewMediaItem::builder()
            .library_id(lib.id)
            .path(file_path.to_string_lossy().to_string())
            .size(17)
            .mtime(1)
            .created_at(1)
            .updated_at(1)
            .build()
            .expect("build item");

        let item = mariner_core::models::media_item::insert(&db.handle, &item)
            .await
            .expect("insert item");

        let probe = mariner_core::ProbedTechnicalInfo {
            container: Some("matroska,webm".into()),
            video_codec: Some("h264".into()),
            audio_codec: Some("aac".into()),
            resolution_width: None,
            resolution_height: None,
            duration_seconds: Some(60.0),
            ..mariner_core::ProbedTechnicalInfo::default()
        };
        mariner_core::models::technical_info::store_probe_result(
            &db.pool,
            &db.handle,
            item.id.clone(),
            &probe,
        )
        .await
        .expect("store probe");

        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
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

        let response = app
            .oneshot(
                Request::builder()
                    .method("HEAD")
                    .uri(format!(
                        "/api/v1/items/{}/stream?container=webm&video_codec=av1&audio_codec=opus",
                        item.id
                    ))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);
        assert!(response.headers().get(header::CONTENT_TYPE).is_some());
        // HEAD for transcode: no Content-Length (same as GET transcode).
        // M3: the serve-mode header tells the player's remux finalize poll
        // this is a transcode FALLBACK (never finalizing), not a growing
        // remux — the poll stops and re-enables seeking on it.
        assert_eq!(
            response
                .headers()
                .get(SERVE_MODE_HEADER)
                .map(|v| v.to_str().unwrap_or("")),
            Some("transcode")
        );
    }
}
