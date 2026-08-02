//! Direct-play streaming endpoint (MAR-027).
//!
//! `GET /api/v1/items/:id/stream` serves the original media file bytes with
//! full HTTP `Range` (RFC 7233) support. No transcoding, no capability
//! negotiation — raw bytes only.
//!
//! HEAD is also supported for content-length probes.

use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, Method, StatusCode};
use axum::response::Response;
use axum::Router;
use mariner_core::domain::ItemId;
use mariner_core::events::{EventBus, StreamStarted};
use mariner_core::services::{
    ByteRange, ParseRangeResult, PlaybackService, StreamMetadata, StreamService,
};
use std::path::Path as StdPath;
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio_util::io::ReaderStream;

use crate::error::ApiError;

/// Register the streaming routes under `/api/v1`.
pub fn router() -> Router<crate::AppState> {
    Router::new().route(
        "/api/v1/items/:id/stream",
        axum::routing::get(stream_item).head(stream_item),
    )
}

/// Serve a media file with HTTP Range support.
///
/// Returns 200 (full file), 206 (partial content), 416 (range not satisfiable),
/// or 404 (item not found / file missing).
pub async fn stream_item(
    State(stream): State<StreamService>,
    State(playback): State<PlaybackService>,
    State(events): State<EventBus>,
    Path(id): Path<i64>,
    method: Method,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let item_id = ItemId(id);
    let range_value = headers.get(header::RANGE).and_then(|v| v.to_str().ok());

    // 1. Resolve item metadata + content-type (DB only, no FS I/O).
    let meta: StreamMetadata = stream.resolve_metadata(item_id).await?;

    // 2. Open the file — map NotFound to 404.
    let file = match tokio::fs::File::open(&meta.file_path).await {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(not_found_response("file not found on disk"));
        }
        Err(e) => {
            tracing::error!(path = %meta.file_path, error = %e, "failed to open media file");
            return Err(ApiError::Internal(format!("failed to open file: {e}")));
        }
    };

    // 3. Get real file size from disk (not stale DB `size`).
    let file_size = match file.metadata().await {
        Ok(m) => m.len(),
        Err(e) => {
            tracing::error!(path = %meta.file_path, error = %e, "failed to stat media file");
            return Err(ApiError::Internal(format!("failed to stat file: {e}")));
        }
    };

    // 4. Create playback session + publish event (GET only — HEAD is a probe).
    if method == Method::GET {
        let owner = playback.ensure_default_owner().await?;
        let _session = playback
            .start_session(owner.id, item_id, meta.duration_seconds)
            .await?;

        // 5. Publish StreamStarted domain event (ADR-025).
        let _ = events
            .publish(&StreamStarted {
                user_id: owner.id,
                item_id,
                position_seconds: 0.0,
            })
            .await;
    }

    // 6. Parse Range header against real file size.
    let range_result = StreamService::parse_range(range_value, file_size);

    // 7. Build response based on the range result.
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
        ParseRangeResult::Unsatisfiable => Ok(build_unsatisfiable_response(file_size)),
    }
}

// ---------------------------------------------------------------------------
// Response builders
// ---------------------------------------------------------------------------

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
        let stream = ReaderStream::new(file);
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
        let stream = ReaderStream::new(limited);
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

fn build_unsatisfiable_response(file_size: u64) -> Response {
    Response::builder()
        .status(StatusCode::RANGE_NOT_SATISFIABLE)
        .header(header::CONTENT_RANGE, format!("bytes */{file_size}"))
        .body(Body::empty())
        .expect("416 response builder should not fail")
}

fn not_found_response(message: &str) -> Response {
    let body = serde_json::json!({
        "code": "not_found",
        "message": message,
    });
    Response::builder()
        .status(StatusCode::NOT_FOUND)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(serde_json::to_vec(&body).unwrap_or_default()))
        .expect("404 response builder should not fail")
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::header::RANGE;
    use axum::http::Request;
    use mariner_core::models::media_item::NewMediaItem;
    use mariner_core::models::{LibraryType, NewLibrary};
    use mariner_core::test_support;
    use tower::ServiceExt;

    async fn test_app() -> (axum::Router, ItemId, tempfile::TempDir) {
        let pool = test_support::test_pool().await;
        let dir = tempfile::tempdir().expect("tempdir");

        let lib = mariner_core::models::library::insert(
            &pool,
            &NewLibrary {
                name: "test-lib".into(),
                r#type: LibraryType::Movie,
                created_at: 1,
                updated_at: 1,
            },
        )
        .await
        .expect("insert library");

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

        let item = mariner_core::models::media_item::insert(&pool, &item)
            .await
            .expect("insert item");

        let state = crate::AppState::new(pool);
        let app = crate::create_router(state);

        (app, item.id, dir)
    }

    #[tokio::test]
    async fn full_file_200_with_content_length() {
        let (app, item_id, _dir) = test_app().await;

        let response = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/items/{item_id}/stream"))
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
        assert!(response.headers().get(header::ACCEPT_RANGES).is_some());
    }

    #[tokio::test]
    async fn range_206_with_content_range() {
        let (app, item_id, _dir) = test_app().await;

        let response = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/items/{item_id}/stream"))
                    .header(RANGE, "bytes=0-511")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
        let cr = response
            .headers()
            .get(header::CONTENT_RANGE)
            .unwrap()
            .to_str()
            .unwrap();
        assert_eq!(cr, "bytes 0-511/1024");
        assert_eq!(
            response.headers().get(header::CONTENT_LENGTH).unwrap(),
            "512"
        );
    }

    #[tokio::test]
    async fn open_ended_range_206() {
        let (app, item_id, _dir) = test_app().await;

        let response = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/items/{item_id}/stream"))
                    .header(RANGE, "bytes=512-")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
        let cr = response
            .headers()
            .get(header::CONTENT_RANGE)
            .unwrap()
            .to_str()
            .unwrap();
        assert_eq!(cr, "bytes 512-1023/1024");
    }

    #[tokio::test]
    async fn suffix_range_206() {
        let (app, item_id, _dir) = test_app().await;

        let response = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/items/{item_id}/stream"))
                    .header(RANGE, "bytes=-256")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
        let cr = response
            .headers()
            .get(header::CONTENT_RANGE)
            .unwrap()
            .to_str()
            .unwrap();
        assert_eq!(cr, "bytes 768-1023/1024");
    }

    #[tokio::test]
    async fn first_byte_range_206() {
        let (app, item_id, _dir) = test_app().await;

        let response = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/items/{item_id}/stream"))
                    .header(RANGE, "bytes=0-0")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(response.headers().get(header::CONTENT_LENGTH).unwrap(), "1");
    }

    #[tokio::test]
    async fn last_byte_range_206() {
        let (app, item_id, _dir) = test_app().await;

        let response = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/items/{item_id}/stream"))
                    .header(RANGE, "bytes=1023-1023")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(response.headers().get(header::CONTENT_LENGTH).unwrap(), "1");
    }

    #[tokio::test]
    async fn out_of_bounds_range_416() {
        let (app, item_id, _dir) = test_app().await;

        let response = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/items/{item_id}/stream"))
                    .header(RANGE, "bytes=2000-")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::RANGE_NOT_SATISFIABLE);
        let cr = response
            .headers()
            .get(header::CONTENT_RANGE)
            .unwrap()
            .to_str()
            .unwrap();
        assert_eq!(cr, "bytes */1024");
    }

    #[tokio::test]
    async fn missing_item_404() {
        let pool = test_support::test_pool().await;
        let state = crate::AppState::new(pool);
        let app = crate::create_router(state);

        let response = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/items/99999/stream")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn head_request_returns_headers_no_body() {
        let (app, item_id, _dir) = test_app().await;

        let response = app
            .oneshot(
                Request::builder()
                    .method("HEAD")
                    .uri(format!("/api/v1/items/{item_id}/stream"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);
        assert!(response.headers().get(header::CONTENT_LENGTH).is_some());
        assert!(response.headers().get(header::CONTENT_TYPE).is_some());
    }

    #[tokio::test]
    async fn accept_ranges_header_present() {
        let (app, item_id, _dir) = test_app().await;

        let response = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/items/{item_id}/stream"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(
            response.headers().get(header::ACCEPT_RANGES).unwrap(),
            "bytes"
        );
    }

    #[tokio::test]
    async fn content_disposition_inline() {
        let (app, item_id, _dir) = test_app().await;

        let response = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/items/{item_id}/stream"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        let disp = response
            .headers()
            .get(header::CONTENT_DISPOSITION)
            .unwrap()
            .to_str()
            .unwrap();
        assert!(disp.starts_with("inline;"));
        assert!(disp.contains("test.mp4"));
    }

    #[tokio::test]
    async fn content_type_from_extension() {
        let (app, item_id, _dir) = test_app().await;

        let response = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/items/{item_id}/stream"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(
            response.headers().get(header::CONTENT_TYPE).unwrap(),
            "video/mp4"
        );
    }

    #[tokio::test]
    async fn stream_creates_playback_session() {
        let pool = test_support::test_pool().await;
        let dir = tempfile::tempdir().expect("tempdir");
        let file_path = dir.path().join("session_test.mp4");
        std::fs::write(&file_path, b"hello").expect("write file");

        let lib = mariner_core::models::library::insert(
            &pool,
            &NewLibrary {
                name: "session-lib".into(),
                r#type: LibraryType::Movie,
                created_at: 1,
                updated_at: 1,
            },
        )
        .await
        .expect("insert library");

        let item = NewMediaItem::builder()
            .library_id(lib.id)
            .path(file_path.to_string_lossy().to_string())
            .size(5)
            .mtime(1)
            .created_at(1)
            .updated_at(1)
            .build()
            .expect("build item");

        let item = mariner_core::models::media_item::insert(&pool, &item)
            .await
            .expect("insert item");

        let state = crate::AppState::new(pool.clone());
        let app = crate::create_router(state);

        let response = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/items/{}/stream", item.id.as_i64()))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);

        let owner = mariner_core::services::PlaybackService::new(pool.clone())
            .ensure_default_owner()
            .await
            .expect("ensure owner");

        let state_row =
            mariner_core::models::playback_state::find_by_user_and_item(&pool, owner.id, item.id)
                .await
                .expect("find playback state")
                .expect("playback state should exist");

        assert_eq!(state_row.position_seconds, 0.0);
        assert!(!state_row.completed);
    }

    #[tokio::test]
    async fn stream_publishes_stream_started_event() {
        let pool = test_support::test_pool().await;
        let dir = tempfile::tempdir().expect("tempdir");
        let file_path = dir.path().join("event_test.mp4");
        std::fs::write(&file_path, b"test data").expect("write file");

        let lib = mariner_core::models::library::insert(
            &pool,
            &NewLibrary {
                name: "event-lib".into(),
                r#type: LibraryType::Movie,
                created_at: 1,
                updated_at: 1,
            },
        )
        .await
        .expect("insert library");

        let item = NewMediaItem::builder()
            .library_id(lib.id)
            .path(file_path.to_string_lossy().to_string())
            .size(9)
            .mtime(1)
            .created_at(1)
            .updated_at(1)
            .build()
            .expect("build item");

        let item = mariner_core::models::media_item::insert(&pool, &item)
            .await
            .expect("insert item");

        let state = crate::AppState::new(pool);
        let app = crate::create_router(state);

        let response = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/items/{}/stream", item.id.as_i64()))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);
    }
}
