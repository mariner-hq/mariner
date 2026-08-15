//! Download endpoints for offline sync.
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
use crate::middleware::{require_admin, AuthUser};
use crate::routes::dto::{AdminDownloadResponse, DownloadResponse};
use crate::routes::serve::serve_file;
use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::Response;
use axum::{Json, Router};
use mariner_core::domain::{DownloadId, ItemId};
use mariner_core::services::DownloadService;
use serde::Deserialize;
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
        .route(
            "/api/v1/admin/downloads",
            axum::routing::get(list_admin_downloads),
        )
        .route(
            "/api/v1/admin/downloads/:id",
            axum::routing::delete(delete_admin_download),
        )
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct DownloadRequest {
    device_id: String,
}

#[derive(Debug, Deserialize)]
struct ListDownloadsQuery {
    device_id: Option<String>,
}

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
        "video/mp4",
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

/// List every download across all users (expired included). Admin only.
#[utoipa::path(
    get,
    path = "/api/v1/admin/downloads",
    tag = "downloads",
    responses(
        (status = 200, description = "All downloads with owning user", body = Vec<AdminDownloadResponse>),
        (status = 403, description = "Admin only", body = ErrorBody),
    )
)]
async fn list_admin_downloads(
    State(service): State<DownloadService>,
    State(pool): State<sqlx::SqlitePool>,
    auth: AuthUser,
) -> Result<Json<Vec<AdminDownloadResponse>>, ApiError> {
    require_admin(&auth)?;

    let downloads = service.list_all_admin().await?;
    // One stat pass over all listed rows — never per-row blocking stats
    // inside the async handler (ADR-016).
    let paths: Vec<std::path::PathBuf> = downloads
        .iter()
        .map(|d| std::path::PathBuf::from(&d.file_path))
        .collect();
    let exists = tokio::task::spawn_blocking(move || {
        paths.iter().map(|p| p.is_file()).collect::<Vec<bool>>()
    })
    .await
    .map_err(|e| ApiError::Internal(format!("stat task failed: {e}")))?;

    let titles = title_for_downloads(&pool, &downloads).await?;
    let dtos = downloads
        .iter()
        .zip(exists.iter())
        .map(|(d, file_exists)| {
            AdminDownloadResponse::from_download(
                d,
                titles.get(&d.id).map_or("", |s| s.as_str()),
                *file_exists,
            )
        })
        .collect();
    Ok(Json(dtos))
}

/// Delete any download record (owner check bypassed) and its cache file.
/// Admin only.
#[utoipa::path(
    delete,
    path = "/api/v1/admin/downloads/{id}",
    tag = "downloads",
    params(
        ("id" = String, Path, description = "Download record ID"),
    ),
    responses(
        (status = 204, description = "Download deleted"),
        (status = 404, description = "Download not found"),
        (status = 422, description = "Invalid id", body = ErrorBody),
        (status = 403, description = "Admin only", body = ErrorBody),
    )
)]
async fn delete_admin_download(
    State(service): State<DownloadService>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    require_admin(&auth)?;
    service
        .delete_download_admin(DownloadId::parse_str(&id)?)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Effective titles for the listed downloads' items — one batched lookup.
async fn title_for_downloads(
    pool: &sqlx::SqlitePool,
    downloads: &[mariner_core::models::download::DownloadWithUser],
) -> Result<std::collections::HashMap<mariner_core::domain::DownloadId, String>, ApiError> {
    let item_ids: Vec<ItemId> = downloads.iter().map(|d| d.media_item_id.clone()).collect();
    let metadata =
        mariner_core::models::media_metadata::find_by_media_item_ids(pool, &item_ids).await?;
    let by_item: std::collections::HashMap<_, _> = metadata
        .into_iter()
        .map(|m| (m.media_item_id, m.title))
        .collect();
    Ok(downloads
        .iter()
        .map(|d| {
            let title = by_item
                .get(&d.media_item_id)
                .cloned()
                .unwrap_or_else(|| "untitled".to_owned());
            (d.id.clone(), title)
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_helpers::authenticated_test_state;
    use axum::body::Body;
    use axum::http::Request;
    use http_body_util::BodyExt;
    use mariner_core::models::download::{self, NewDownload};
    use mariner_core::models::library::LibraryType;
    use mariner_core::test_support::{now_secs, test_db};
    use mariner_core::write_actor::WriteActorHandle;
    use tower::util::ServiceExt;

    async fn body_json(response: axum::response::Response) -> serde_json::Value {
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        serde_json::from_slice(&bytes).unwrap()
    }

    async fn seed_item(
        handle: &WriteActorHandle,
        name: &str,
    ) -> (mariner_core::ItemId, tempfile::TempDir) {
        let dir = tempfile::tempdir().expect("tempdir for test media file");
        let file_path = dir.path().join(format!("{name}.mkv"));
        std::fs::write(&file_path, b"fake media content").expect("write test file");

        let lib = mariner_core::test_support::seed_library(
            handle,
            &format!("test_lib_dl_{name}"),
            LibraryType::Movie,
            "",
        )
        .await;
        let item = mariner_core::test_support::seed_media_item(
            handle,
            &lib.id,
            &file_path.to_string_lossy(),
        )
        .await;
        (item.id, dir)
    }

    async fn seed_download_row(
        handle: &mariner_core::write_actor::WriteActorHandle,
        user_id: mariner_core::UserId,
        item_id: mariner_core::ItemId,
        device_id: &str,
    ) -> (mariner_core::DownloadId, tempfile::TempDir) {
        let t = now_secs();
        let dir = tempfile::tempdir().expect("tempdir for cached download");
        let dl_path = dir.path().join("cached.mp4");
        std::fs::write(&dl_path, b"fake cached content").expect("write fake cached file");

        let dl = download::insert(
            handle,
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

    #[tokio::test]
    async fn request_download_with_nonexistent_item_returns_404() {
        let (state, token, _db) = authenticated_test_state().await;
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
        let db = test_db().await;
        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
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

    #[tokio::test]
    async fn serve_download_returns_file_with_attachment_header() {
        let db = test_db().await;
        let (item_id, _item_dir) = seed_item(&db.handle, "test_movie").await;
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

        let (dl_id, _dl_dir) = seed_download_row(&db.handle, user.id, item_id, "phone-1").await;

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
        let (state, token, _db) = authenticated_test_state().await;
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
        let db = test_db().await;
        let (item_id, _item_dir) = seed_item(&db.handle, "owned_movie").await;

        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
        let owner = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .expect("register admin");
        let (dl_id, _dl_dir) = seed_download_row(&db.handle, owner.id, item_id, "phone-1").await;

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

    #[tokio::test]
    async fn delete_download_returns_204_and_then_404() {
        let db = test_db().await;
        let (item_id, _item_dir) = seed_item(&db.handle, "deletable").await;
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
        let (dl_id, _dl_dir) = seed_download_row(&db.handle, user.id, item_id, "phone-1").await;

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

    #[tokio::test]
    async fn list_downloads_with_device_filter() {
        let db = test_db().await;
        let (item_id, _item_dir) = seed_item(&db.handle, "listable").await;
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

        seed_download_row(&db.handle, user.id.clone(), item_id.clone(), "phone-a").await;
        seed_download_row(&db.handle, user.id, item_id, "phone-b").await;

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
        let db = test_db().await;
        let (item_id, _item_dir) = seed_item(&db.handle, "multi_device").await;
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

        seed_download_row(&db.handle, user.id.clone(), item_id.clone(), "phone-a").await;
        seed_download_row(&db.handle, user.id, item_id, "tablet-x").await;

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
        let db = test_db().await;
        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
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

    #[tokio::test]
    async fn admin_downloads_requires_admin() {
        let (state, token, _db) = authenticated_test_state().await;
        let standard = mariner_core::test_support::seed_user(&_db.handle, "standard", false).await;
        let standard_token = state
            .auth_service
            .create_session(standard.id)
            .await
            .unwrap();
        let app = router().with_state(state);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/admin/downloads")
                    .header("cookie", format!("mariner_session={standard_token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/admin/downloads")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert!(body.as_array().unwrap().is_empty());
    }

    #[tokio::test]
    async fn admin_downloads_lists_all_users_with_file_state() {
        let db = test_db().await;
        let (item_id, _item_dir) = seed_item(&db.handle, "admin_list").await;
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

        let (dl_id, _dir) = seed_download_row(&db.handle, user.id, item_id, "phone-a").await;
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/admin/downloads")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        let arr = body.as_array().unwrap();
        assert_eq!(arr.len(), 1);
        assert_eq!(arr[0]["id"], dl_id.to_string());
        assert_eq!(arr[0]["username"], "admin");
        assert_eq!(arr[0]["device_id"], "phone-a");
        assert!(arr[0]["file_exists"].as_bool().unwrap());
    }

    #[tokio::test]
    async fn admin_delete_download_removes_row_and_file() {
        let db = test_db().await;
        let (item_id, _item_dir) = seed_item(&db.handle, "admin_delete").await;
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

        let (dl_id, dir) = seed_download_row(&db.handle, user.id, item_id, "phone-a").await;
        let cached_file = dir.path().join("cached.mp4");
        assert!(cached_file.exists());
        let app = router().with_state(state);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri(format!("/api/v1/admin/downloads/{dl_id}"))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NO_CONTENT);
        assert!(!cached_file.exists(), "cached file removed");

        // Missing id after delete → 404.
        let res = app
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri(format!("/api/v1/admin/downloads/{dl_id}"))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
    }
}
