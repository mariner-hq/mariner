//! HLS adaptive-bitrate streaming endpoints.
//!
//! Two endpoints:
//! - `GET /api/v1/items/:id/hls` — initiate an HLS session, returns the
//!   master playlist URL.
//! - `GET /api/v1/hls/:session_id/*path` — serve `.m3u8` playlists and
//!   `.ts` segment files from the HLS cache.

use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{header, StatusCode};
use axum::response::Response;
use axum::Router;
use mariner_core::domain::ItemId;
use mariner_core::events::{EventBus, StreamStarted};
use mariner_core::parental::ContentRestriction;
use mariner_core::services::{
    HlsService, HlsSessionInfo, PlaybackService, StreamMetadata, StreamService,
};
use serde::Serialize;
use std::path::PathBuf;
use tokio_util::io::ReaderStream;
use utoipa::ToSchema;

use crate::error::ApiError;
use crate::middleware::AuthUser;

/// Register HLS routes under `/api/v1`.
pub fn router() -> Router<crate::AppState> {
    Router::new()
        .route(
            "/api/v1/items/:id/hls",
            axum::routing::get(start_hls_session),
        )
        .route(
            "/api/v1/hls/:session_id/*path",
            axum::routing::get(serve_hls_file).head(serve_hls_file),
        )
}

/// Response body for a newly-created HLS session.
#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct HlsSessionResponse {
    session_id: String,
    master_playlist_url: String,
    active_tiers: Vec<String>,
}

impl HlsSessionResponse {
    fn from_info(info: &HlsSessionInfo) -> Self {
        Self {
            session_id: info.session_id.clone(),
            master_playlist_url: format!("/api/v1/hls/{}/master.m3u8", info.session_id),
            active_tiers: info.tiers.iter().map(|t| t.name.to_string()).collect(),
        }
    }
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
        ("id" = String, Path, description = "Media item ID")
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
) -> Result<Response, ApiError> {
    let item_id = ItemId::parse_str(&id)?;

    // Resolve item metadata (validates the item exists, the file is present,
    // and — for restricted sessions — the item is viewable).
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

    let _session = playback
        .start_session(
            auth.id(),
            item_id.clone(),
            meta.duration_seconds,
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

    let file_path = std::path::Path::new(&meta.file_path);
    let info = hls
        .start_session(&stream.pool(), item_id, file_path, restriction.as_ref())
        .await?;

    let body = HlsSessionResponse::from_info(&info);
    let json = serde_json::to_vec(&body)
        .map_err(|e| ApiError::Internal(format!("failed to serialize response: {e}")))?;

    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(json))
        .map_err(|e| ApiError::Internal(format!("failed to build response: {e}")))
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
    _auth: AuthUser,
    Path((session_id, file_path)): Path<(String, String)>,
) -> Result<Response, ApiError> {
    let session_dir = match hls.session_dir(&session_id) {
        Some(dir) => dir,
        // Not a well-formed UUID — never join the raw segment into the cache
        // path (a `..` session id would escape the cache dir). 404 keeps the
        // session-id format private, same as an expired session.
        None => return hls_not_found(),
    };

    // Prevent path traversal: the resolved path must stay within the session dir.
    let resolved = normalize_hls_path(&session_dir, &file_path)?;

    // Touch the session directory to update its mtime (keeps the session alive).
    if let Err(e) = mariner_core::hls::touch_session_dir(&session_dir).await {
        tracing::warn!(
            session_id = %session_id,
            error = %e,
            "failed to touch HLS session dir; session may expire prematurely"
        );
    }

    match tokio::fs::File::open(&resolved).await {
        Ok(file) => {
            let metadata = file
                .metadata()
                .await
                .map_err(|e| ApiError::Internal(format!("failed to stat HLS file: {e}")))?;

            let content_type = mime_for_path(&file_path);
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
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => hls_not_found(),
        Err(e) => Err(ApiError::Internal(format!("failed to open HLS file: {e}"))),
    }
}

/// 404 response for a missing/invalid HLS session or file — the same shape as
/// the not-found errors elsewhere in the API (`code: "not_found"`).
fn hls_not_found() -> Result<Response, ApiError> {
    let body = serde_json::to_vec(&serde_json::json!({
        "code": "not_found",
        "message": "HLS file not found (session may not be ready or has expired)",
    }))
    .map_err(|e| ApiError::Internal(format!("failed to serialize 404 body: {e}")))?;
    Response::builder()
        .status(StatusCode::NOT_FOUND)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body))
        .map_err(|e| ApiError::Internal(format!("failed to build response: {e}")))
}

/// Resolve an MIME type for an HLS file path.
fn mime_for_path(path: &str) -> &'static str {
    if path.ends_with(".m3u8") {
        "application/vnd.apple.mpegurl"
    } else if path.ends_with(".ts") {
        "video/mp2t"
    } else if path.ends_with(".m4s") {
        // Forward-looking: fMP4 segments not yet produced (ffmpeg uses
        // `-hls_segment_type mpegts` for .ts in v1). This arm exists so
        // the code is ready when fMP4 is enabled.
        "video/iso.segment"
    } else {
        "application/octet-stream"
    }
}

/// Resolve and validate an HLS file path, preventing directory traversal.
///
/// The resolved path must be a descendant of `session_dir`.
fn normalize_hls_path(session_dir: &std::path::Path, file_path: &str) -> Result<PathBuf, ApiError> {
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

    match resolved.canonicalize() {
        Ok(canon) => {
            let canon_session = session_dir
                .canonicalize()
                .unwrap_or_else(|_| session_dir.to_path_buf());
            if !canon.starts_with(&canon_session) {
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

    #[test]
    fn normalize_rejects_traversal() {
        let dir = std::path::Path::new("/tmp/hls/abc123");
        let result = normalize_hls_path(dir, "../other/file.m3u8");
        assert!(result.is_err());
    }

    #[test]
    fn normalize_allows_valid_path() {
        let dir = std::path::Path::new("/tmp/hls/abc123");
        let result = normalize_hls_path(dir, "master.m3u8");
        assert!(result.is_ok());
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
        // accepts any version; ItemId::new() is a convenient v7 uuid string.
        let session = mariner_core::domain::ItemId::new().to_string();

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
}
