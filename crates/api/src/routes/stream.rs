//! Direct-play and transcode streaming endpoints.
//!
//! `GET /api/v1/items/:id/stream` serves media file bytes with full HTTP
//! `Range` (RFC 7233) support for direct play, plus optional software
//! transcoding when the client sends a target profile the source can't
//! satisfy directly.
//!
//! # Query parameters
//!
//! All optional. When absent, the handler direct-plays.
//! When present, they activate the capability-decision layer:
//!
//! - `container` — target container, e.g. "mp4"
//! - `video_codec` — target video codec, e.g. "h264"
//! - `audio_codec` — target audio codec, e.g. "aac"
//!
//! HEAD is supported for content-length probes (direct-play only; transcode
//! has no Content-Length).

use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, Method, StatusCode};
use axum::response::Response;
use axum::Router;
use mariner_core::domain::ItemId;
use mariner_core::events::{EventBus, StreamStarted};
use mariner_core::parental::ContentRestriction;
use mariner_core::services::{
    ByteRange, ParseRangeResult, PlaybackService, PlaybackSessionOptions, StreamMetadata,
    StreamService, TranscodeProfile, TranscodeService,
};
use serde::Deserialize;
use std::path::Path as StdPath;
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio_util::io::ReaderStream;

use crate::error::ApiError;
use crate::middleware::AuthUser;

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

/// Serve a media file — direct play or transcode based on client profile.
///
/// Supports HTTP `Range` (RFC 7233) for direct play. Optional query
/// parameters (`container`, `video_codec`, `audio_codec`) trigger the
/// capability-decision layer.
#[utoipa::path(
    get,
    path = "/api/v1/items/{id}/stream",
    params(
        ("id" = String, Path, description = "Media item ID"),
        ("container" = Option<String>, Query, description = "Target container (e.g. mp4)"),
        ("video_codec" = Option<String>, Query, description = "Target video codec (e.g. h264)"),
        ("audio_codec" = Option<String>, Query, description = "Target audio codec (e.g. aac)")
    ),
    responses(
        (status = 200, description = "Full file served (direct play)"),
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
// benefit (ADR-020 acknowledges the ergonomics wart and accepts it here).
#[allow(clippy::too_many_arguments)]
pub async fn stream_item(
    State(stream): State<StreamService>,
    State(transcode): State<TranscodeService>,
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
        auth.user.max_content_rating.as_deref(),
        auth.pin_override_active,
    );

    let meta: StreamMetadata = stream
        .resolve_metadata(
            item_id.clone(),
            restriction.as_ref(),
            Some((&auth.id(), auth.is_admin())),
        )
        .await?;

    // Create the playback session and publish the stream event only for GET — HEAD is a probe.
    if method == Method::GET {
        let _session = playback
            .start_session(
                auth.id(),
                item_id.clone(),
                PlaybackSessionOptions {
                    position_seconds: 0.0,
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
                position_seconds: 0.0,
            })
            .await;
    }

    serve_media(
        &stream,
        &transcode,
        item_id,
        meta,
        range_value,
        query,
        method,
    )
    .await
}

/// Serve already-resolved media bytes with the full range/transcode decision
/// layer — shared by the authenticated stream route and the guest share
/// stream route.
///
/// The caller is responsible for authorizing access to `item_id` *before*
/// calling this: the authenticated route enforces parental restrictions via
/// `resolve_metadata`'s restriction, the guest route scope-checks the share
/// token first. No playback session or `StreamStarted` event is created here
/// — the authenticated route owns those (guests never create playback state).
pub(crate) async fn serve_media(
    stream: &StreamService,
    transcode: &TranscodeService,
    item_id: ItemId,
    meta: StreamMetadata,
    range_value: Option<&str>,
    query: TranscodeQuery,
    method: Method,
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

    let profile = query.into_profile();

    if let Some(ref profile) = profile {
        let tech_info: Option<mariner_core::models::technical_info::MediaTechnicalInfo> =
            match stream.technical_info(item_id.clone()).await {
                Ok(ti) => ti,
                Err(e) => {
                    tracing::warn!(error = %e, item_id = %item_id, "failed to fetch probe data; falling back to direct play");
                    None
                }
            };

        if !TranscodeService::can_direct_play(tech_info.as_ref(), profile) {
            tracing::info!(
                item_id = %item_id,
                profile = ?profile,
                "stream transcoding"
            );
            return build_transcode_response(transcode, &meta, profile, method).await;
        }
    }

    // Direct play: compatible profile, no profile requested, or no probe data.
    let file = match tokio::fs::File::open(&meta.file_path).await {
        Ok(f) => f,
        Err(e) => {
            tracing::error!(path = %meta.file_path, error = %e, "failed to open media file");
            return Err(ApiError::Internal(format!("failed to open file: {e}")));
        }
    };

    let range_result = StreamService::parse_range(range_value, file_size);

    let filename = StdPath::new(&meta.file_path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("stream");

    match range_result {
        ParseRangeResult::Full => {
            build_full_response(file, file_size, &meta.content_type, filename, method).await
        }
        ParseRangeResult::Partial(range) => {
            build_partial_response(file, range, file_size, &meta.content_type, filename, method)
                .await
        }
        ParseRangeResult::Unsatisfiable => Ok(build_unsatisfiable_response(file_size)?),
    }
}

/// Spawn ffmpeg and stream its stdout as the HTTP response body.
///
/// Returns 200 with chunked transfer encoding. No Content-Length (output
/// size is unknown). No Range support in v1.
async fn build_transcode_response(
    service: &TranscodeService,
    meta: &StreamMetadata,
    profile: &TranscodeProfile,
    method: Method,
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
        let mut session = service.start_transcode(input, profile).await?;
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
        .header(
            header::CONTENT_DISPOSITION,
            format!("inline; filename=\"{filename}\""),
        )
        .body(body)
        .map_err(|e| ApiError::Internal(format!("failed to build response: {e}")))?;

    Ok(response)
}

/// A stream that holds a [`mariner_core::transcode::TranscodeSession`]
/// alive while its stdout is being read. When the stream is dropped
/// (client disconnects or the stream finishes), the session is dropped
/// and the child process is killed.
struct TranscodeBodyStream {
    _session: mariner_core::transcode::TranscodeSession,
    inner: ReaderStream<tokio::process::ChildStdout>,
}

impl TranscodeBodyStream {
    fn new(
        session: mariner_core::transcode::TranscodeSession,
        stdout: tokio::process::ChildStdout,
    ) -> Self {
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
            format!("inline; filename=\"{filename}\""),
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
            format!("inline; filename=\"{filename}\""),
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
    use axum::http::header::RANGE;
    use axum::http::Request;
    use mariner_core::models::media_item::NewMediaItem;
    use mariner_core::models::LibraryType;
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
        // Source is .mp4 with h264+aac (probe data not seeded, so this tests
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
        let probe = mariner_core::probe::ProbedTechnicalInfo {
            container: Some("matroska,webm".into()),
            video_codec: Some("h264".into()),
            audio_codec: Some("aac".into()),
            resolution_width: Some(1920),
            resolution_height: Some(1080),
            duration_seconds: Some(120.0),
            audio_tracks: vec![],
            subtitle_tracks: vec![],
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

        // Profile wants webm+vp9+opus — incompatible with mkv+h264+aac source.
        let response = app
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/api/v1/items/{}/stream?container=webm&video_codec=vp9&audio_codec=opus",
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
        let probe = mariner_core::probe::ProbedTechnicalInfo {
            container: Some("matroska,webm".into()),
            video_codec: Some("h264".into()),
            audio_codec: Some("aac".into()),
            resolution_width: Some(1920),
            resolution_height: Some(1080),
            duration_seconds: Some(120.0),
            audio_tracks: vec![],
            subtitle_tracks: vec![],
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
                        "/api/v1/items/{}/stream?container=webm&video_codec=vp9&audio_codec=opus",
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

        let probe = mariner_core::probe::ProbedTechnicalInfo {
            container: Some("matroska,webm".into()),
            video_codec: Some("h264".into()),
            audio_codec: Some("aac".into()),
            resolution_width: None,
            resolution_height: None,
            duration_seconds: Some(60.0),
            audio_tracks: vec![],
            subtitle_tracks: vec![],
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
                        "/api/v1/items/{}/stream?container=webm&video_codec=vp9&audio_codec=opus",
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
    }
}
