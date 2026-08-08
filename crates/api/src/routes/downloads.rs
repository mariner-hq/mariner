//! Download endpoints for offline sync (MAR-046).
//!
//! - `POST /api/v1/items/:id/download` — request a download (transcodes and
//!   caches the file, returns download metadata).
//! - `GET /api/v1/downloads/:id/file` — serve a cached download file with
//!   Content-Disposition for browser/mobile download.
//! - `DELETE /api/v1/downloads/:id` — remove a download record and its
//!   cached file.
//! - `GET /api/v1/downloads` — list active downloads for the authenticated
//!   user filtered by an optional `device_id` query param.

use crate::error::ApiError;
use crate::error::ErrorBody;
use crate::middleware::auth::AuthUser;
use crate::routes::dto::DownloadResponse;
use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::Response;
use axum::{Json, Router};
use mariner_core::domain::{DownloadId, ItemId};
use mariner_core::services::stream::{ByteRange, ParseRangeResult, StreamService};
use mariner_core::services::DownloadService;
use serde::Deserialize;
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio_util::io::ReaderStream;
use utoipa::ToSchema;

pub fn router() -> Router<crate::AppState> {
    Router::new()
        .route(
            "/api/v1/items/:id/download",
            axum::routing::post(request_download),
        )
        .route(
            "/api/v1/downloads/:id/file",
            axum::routing::get(serve_download).head(serve_download_head),
        )
        .route(
            "/api/v1/downloads/:id",
            axum::routing::delete(delete_download),
        )
        .route("/api/v1/downloads", axum::routing::get(list_downloads))
}

// ---------------------------------------------------------------------------
// Request types
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize, ToSchema)]
pub struct DownloadRequest {
    device_id: String,
}

#[derive(Debug, Deserialize)]
struct ListDownloadsQuery {
    device_id: Option<String>,
}

// ---------------------------------------------------------------------------
// Handlers
// ---------------------------------------------------------------------------

/// Request a download for a media item.
///
/// Transcodes the source file to a 720p h264+AAC mp4, caches the result,
/// and returns download metadata.
#[utoipa::path(
    post,
    path = "/api/v1/items/{id}/download",
    tag = "downloads",
    params(
        ("id" = String, Path, description = "Media item ID"),
    ),
    request_body = DownloadRequest,
    responses(
        (status = 200, description = "Download ready", body = DownloadResponse),
        (status = 404, description = "Item not found"),
        (status = 422, description = "Invalid id", body = ErrorBody),
    )
)]
async fn request_download(
    State(service): State<DownloadService>,
    auth: AuthUser,
    Path(id): Path<String>,
    Json(body): Json<DownloadRequest>,
) -> Result<Json<DownloadResponse>, ApiError> {
    let download = service
        .request_download(auth.user.id, ItemId::parse_str(&id)?, &body.device_id)
        .await?;

    Ok(Json(DownloadResponse::from_download(&download)))
}

/// Serve a cached download file.
///
/// Returns the file with `Content-Disposition: attachment` so browsers
/// and mobile clients download rather than display. Supports Range
/// requests for resumable downloads.
#[utoipa::path(
    get,
    path = "/api/v1/downloads/{id}/file",
    tag = "downloads",
    params(
        ("id" = String, Path, description = "Download record ID"),
    ),
    responses(
        (status = 200, description = "Download file"),
        (status = 404, description = "Download not found or expired"),
        (status = 422, description = "Invalid id", body = ErrorBody),
    )
)]
async fn serve_download(
    State(service): State<DownloadService>,
    auth: AuthUser,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let served = service
        .get_download(auth.user.id, DownloadId::parse_str(&id)?)
        .await?;
    serve_file(
        &served.file_path,
        &served.filename,
        served.file_size,
        &headers,
    )
    .await
}

/// HEAD request for a download file — returns headers only.
async fn serve_download_head(
    State(service): State<DownloadService>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let served = service
        .get_download(auth.user.id, DownloadId::parse_str(&id)?)
        .await?;

    Ok(Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "video/mp4")
        .header(header::CONTENT_LENGTH, served.file_size)
        .header(
            header::CONTENT_DISPOSITION,
            format!("attachment; filename=\"{}\"", served.filename),
        )
        .header(header::ACCEPT_RANGES, "bytes")
        .body(Body::empty())
        .unwrap())
}

/// Delete a download record and its cached file.
#[utoipa::path(
    delete,
    path = "/api/v1/downloads/{id}",
    tag = "downloads",
    params(
        ("id" = String, Path, description = "Download record ID"),
    ),
    responses(
        (status = 204, description = "Download deleted"),
        (status = 404, description = "Download not found"),
        (status = 422, description = "Invalid id", body = ErrorBody),
    )
)]
async fn delete_download(
    State(service): State<DownloadService>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    service
        .delete_download(auth.user.id, DownloadId::parse_str(&id)?)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// List active downloads for the authenticated user.
///
/// Optionally filtered by `device_id` query parameter. When no device_id
/// is provided, returns downloads across all devices.
#[utoipa::path(
    get,
    path = "/api/v1/downloads",
    tag = "downloads",
    params(
        ("device_id" = Option<String>, Query, description = "Filter by device ID"),
    ),
    responses(
        (status = 200, description = "List of active downloads", body = Vec<DownloadResponse>),
    )
)]
async fn list_downloads(
    State(service): State<DownloadService>,
    auth: AuthUser,
    Query(query): Query<ListDownloadsQuery>,
) -> Result<Json<Vec<DownloadResponse>>, ApiError> {
    let downloads = service
        .list_active(auth.user.id, query.device_id.as_deref())
        .await?;

    Ok(Json(
        downloads
            .iter()
            .map(DownloadResponse::from_download)
            .collect(),
    ))
}

// ---------------------------------------------------------------------------
// File serving helper
// ---------------------------------------------------------------------------

async fn serve_file(
    path: &std::path::Path,
    filename: &str,
    file_size: i64,
    request_headers: &HeaderMap,
) -> Result<Response, ApiError> {
    let file = tokio::fs::File::open(path)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;

    let range_header = request_headers
        .get(header::RANGE)
        .and_then(|v| v.to_str().ok());

    let range_result = StreamService::parse_range(range_header, file_size as u64);

    match range_result {
        ParseRangeResult::Partial(ByteRange { start, end }) => {
            let length = end - start + 1;
            let mut reader = tokio::io::BufReader::new(file);
            reader
                .seek(std::io::SeekFrom::Start(start))
                .await
                .map_err(|e| ApiError::Internal(e.to_string()))?;

            let stream = ReaderStream::with_capacity(reader.take(length), 64 * 1024);

            Ok(Response::builder()
                .status(StatusCode::PARTIAL_CONTENT)
                .header(header::CONTENT_TYPE, "video/mp4")
                .header(header::CONTENT_LENGTH, length)
                .header(
                    header::CONTENT_RANGE,
                    format!("bytes {}-{}/{}", start, end, file_size),
                )
                .header(
                    header::CONTENT_DISPOSITION,
                    format!("attachment; filename=\"{}\"", filename),
                )
                .header(header::ACCEPT_RANGES, "bytes")
                .body(Body::from_stream(stream))
                .unwrap())
        }
        ParseRangeResult::Unsatisfiable => Ok(Response::builder()
            .status(StatusCode::RANGE_NOT_SATISFIABLE)
            .header(header::CONTENT_RANGE, format!("bytes */{}", file_size))
            .body(Body::empty())
            .unwrap()),
        ParseRangeResult::Full => {
            let stream = ReaderStream::with_capacity(file, 64 * 1024);
            Ok(Response::builder()
                .header(header::CONTENT_TYPE, "video/mp4")
                .header(header::CONTENT_LENGTH, file_size)
                .header(
                    header::CONTENT_DISPOSITION,
                    format!("attachment; filename=\"{}\"", filename),
                )
                .header(header::ACCEPT_RANGES, "bytes")
                .body(Body::from_stream(stream))
                .unwrap())
        }
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_helpers::authenticated_test_state;
    use axum::body::Body;
    use axum::http::Request;
    use http_body_util::BodyExt;
    use mariner_core::models::download::{self, NewDownload};
    use mariner_core::models::library::{insert, LibraryType, NewLibrary};
    use mariner_core::models::media_item::{self, NewMediaItem};
    use mariner_core::test_support::{now_secs, test_pool};
    use sqlx::SqlitePool;
    use tower::util::ServiceExt;

    async fn body_json(response: axum::response::Response) -> serde_json::Value {
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        serde_json::from_slice(&bytes).unwrap()
    }

    async fn seed_item(pool: &SqlitePool, name: &str) -> (mariner_core::ItemId, tempfile::TempDir) {
        let t = now_secs();
        let dir = tempfile::tempdir().expect("tempdir for test media file");
        let file_path = dir.path().join(format!("{name}.mkv"));
        std::fs::write(&file_path, b"fake media content").expect("write test file");

        let lib = insert(
            pool,
            &NewLibrary {
                name: format!("test_lib_dl_{name}"),
                r#type: LibraryType::Movie,
                path: String::new(),
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("seed library");
        let item = media_item::insert(
            pool,
            &NewMediaItem::builder()
                .library_id(lib.id)
                .path(file_path.to_string_lossy().to_string())
                .size(0)
                .mtime(t)
                .season_id(None)
                .episode_number(None)
                .album_id(None)
                .track_number(None)
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("valid NewMediaItem"),
        )
        .await
        .expect("seed item");
        (item.id, dir)
    }

    async fn seed_download_row(
        pool: &SqlitePool,
        user_id: mariner_core::UserId,
        item_id: mariner_core::ItemId,
        device_id: &str,
    ) -> (mariner_core::DownloadId, tempfile::TempDir) {
        let t = now_secs();
        let dir = tempfile::tempdir().expect("tempdir for cached download");
        let dl_path = dir.path().join("cached.mp4");
        std::fs::write(&dl_path, b"fake cached content").expect("write fake cached file");

        let dl = download::insert(
            pool,
            DownloadId::new(),
            &NewDownload {
                user_id,
                media_item_id: item_id,
                device_id: device_id.to_owned(),
                file_path: dl_path.to_string_lossy().to_string(),
                file_size: 19,
                created_at: t,
                expires_at: t + 86400,
            },
        )
        .await
        .expect("insert download row");
        (dl.id, dir)
    }

    // -- request_download --

    #[tokio::test]
    async fn request_download_with_nonexistent_item_returns_404() {
        let (state, token) = authenticated_test_state().await;
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/items/00000000-0000-4000-8000-000000000000/download")
                    .header("content-type", "application/json")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::from(r#"{"device_id":"phone-1"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn request_download_without_auth_returns_401() {
        let pool = test_pool().await;
        let state = crate::AppState::new(pool, None);
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/items/1/download")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"device_id":"phone-1"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }

    // -- serve_download --

    #[tokio::test]
    async fn serve_download_returns_file_with_attachment_header() {
        let pool = test_pool().await;
        let (item_id, _item_dir) = seed_item(&pool, "test_movie").await;
        let state = crate::AppState::new(pool.clone(), None);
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

        let (dl_id, _dl_dir) = seed_download_row(&pool, user.id, item_id, "phone-1").await;

        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/downloads/{dl_id}/file"))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let content_type = res
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        assert_eq!(content_type, "video/mp4");
        let disposition = res
            .headers()
            .get("content-disposition")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        assert!(
            disposition.starts_with("attachment; filename=\""),
            "expected attachment; got {disposition}"
        );
        assert!(
            disposition.ends_with(".mp4\""),
            "expected .mp4 filename; got {disposition}"
        );
    }

    #[tokio::test]
    async fn serve_download_with_nonexistent_id_returns_404() {
        let (state, token) = authenticated_test_state().await;
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/downloads/00000000-0000-4000-8000-000000000000/file")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn serve_download_wrong_user_returns_404() {
        let pool = test_pool().await;
        let (item_id, _item_dir) = seed_item(&pool, "owned_movie").await;

        let state = crate::AppState::new(pool.clone(), None);
        let owner = state
            .user_service
            .register_first_admin("owner", "password", None)
            .await
            .expect("register owner");
        let (dl_id, _dl_dir) = seed_download_row(&pool, owner.id, item_id, "phone-1").await;

        let second = state
            .user_service
            .create_user("stranger", "password123", None, false)
            .await
            .expect("create stranger");
        let stranger_token = state
            .auth_service
            .create_session(second.id)
            .await
            .expect("create stranger session");

        let app = router().with_state(state);
        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/downloads/{dl_id}/file"))
                    .header("cookie", format!("mariner_session={stranger_token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(
            res.status(),
            StatusCode::NOT_FOUND,
            "stranger accessing owner's download should get 404"
        );
    }

    // -- delete_download --

    #[tokio::test]
    async fn delete_download_returns_204_and_then_404() {
        let pool = test_pool().await;
        let (item_id, _item_dir) = seed_item(&pool, "deletable").await;
        let state = crate::AppState::new(pool.clone(), None);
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
        let (dl_id, _dl_dir) = seed_download_row(&pool, user.id, item_id, "phone-1").await;

        let app = router().with_state(state);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri(format!("/api/v1/downloads/{dl_id}"))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NO_CONTENT);

        let res = app
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri(format!("/api/v1/downloads/{dl_id}"))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
    }

    // -- list_downloads --

    #[tokio::test]
    async fn list_downloads_with_device_filter() {
        let pool = test_pool().await;
        let (item_id, _item_dir) = seed_item(&pool, "listable").await;
        let state = crate::AppState::new(pool.clone(), None);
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

        seed_download_row(&pool, user.id.clone(), item_id.clone(), "phone-a").await;
        seed_download_row(&pool, user.id, item_id, "phone-b").await;

        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/downloads?device_id=phone-a")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        let arr = body.as_array().expect("response should be an array");
        assert_eq!(arr.len(), 1, "should only return downloads for phone-a");
        assert_eq!(arr[0]["device_id"], "phone-a");
    }

    #[tokio::test]
    async fn list_downloads_without_device_returns_all() {
        let pool = test_pool().await;
        let (item_id, _item_dir) = seed_item(&pool, "multi_device").await;
        let state = crate::AppState::new(pool.clone(), None);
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

        seed_download_row(&pool, user.id.clone(), item_id.clone(), "phone-a").await;
        seed_download_row(&pool, user.id, item_id, "tablet-x").await;

        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/downloads")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        let arr = body.as_array().expect("response should be an array");
        assert_eq!(arr.len(), 2, "should return downloads across all devices");
    }

    #[tokio::test]
    async fn list_downloads_without_auth_returns_401() {
        let pool = test_pool().await;
        let state = crate::AppState::new(pool, None);
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/downloads")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }
}
