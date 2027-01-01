//! Download endpoints — enqueue, list, serve, cancel/retry, delete, plus admin views.

pub mod tickets;

use crate::error::{ApiError, ErrorBody};
use crate::middleware::{AuthUser, require_admin};
use crate::routes::dto::PageResponse;
use crate::routes::dto::{AdminDownloadResponse, DownloadOptionsResponse, DownloadResponse};
use crate::routes::pagination::PaginationParams;
use crate::routes::serve::serve_file;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use axum::{Json, Router};
use mariner_core::parental::ContentRestriction;
use mariner_core::services::QueueService;
use mariner_core::services::{
    DownloadActor, DownloadRequest as ServiceRequest, DownloadService, DownloadServiceError,
};
use mariner_core::{DownloadId, ItemId, SubtitleId};
use serde::Deserialize;
use utoipa::ToSchema;

pub fn router() -> Router<crate::AppState> {
    Router::new()
        .merge(tickets::router())
        .route(
            "/api/v1/items/:id/download",
            axum::routing::post(request_download),
        )
        .route(
            "/api/v1/items/:id/download/options",
            axum::routing::get(download_options),
        )
        .route(
            "/api/v1/items/:id/download/original",
            axum::routing::get(serve_original).head(serve_original),
        )
        .route(
            "/api/v1/downloads/:id/file",
            axum::routing::get(serve_download).head(serve_download),
        )
        .route(
            "/api/v1/downloads/:id",
            axum::routing::delete(delete_download),
        )
        .route(
            "/api/v1/downloads/:id/cancel",
            axum::routing::post(cancel_download),
        )
        .route(
            "/api/v1/downloads/:id/retry",
            axum::routing::post(retry_download),
        )
        .route("/api/v1/downloads", axum::routing::get(list_downloads))
        .route(
            "/api/v1/downloads/page",
            axum::routing::get(list_downloads_page),
        )
        .route(
            "/api/v1/admin/downloads/page",
            axum::routing::get(list_admin_downloads_page),
        )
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
    /// Quality tier name (from the options endpoint). Omitted = 720p.
    #[serde(default)]
    tier: Option<String>,
    /// Video codec from the options endpoint. Omitted = H.264.
    #[serde(default)]
    video_codec: Option<String>,
    /// An existing subtitle track to burn in. Omitted = none.
    #[serde(default)]
    subtitle_track_id: Option<String>,
    /// Explicitly request HDR/10-bit output (default false = SDR tone-mapped).
    #[serde(default)]
    hdr: bool,
}

fn actor(auth: &AuthUser) -> DownloadActor {
    DownloadActor {
        user_id: auth.user.id.clone(),
        is_admin: auth.is_admin(),
        device_id: auth.device_id.clone(),
        session_id: Some(auth.session_id.to_string()),
    }
}

fn restriction(auth: &AuthUser) -> Option<ContentRestriction> {
    ContentRestriction::for_session(
        auth.is_admin(),
        auth.profile.max_content_rating.as_deref(),
        auth.pin_override_active,
    )
}

async fn title_for(service: &DownloadService, item_id: &ItemId) -> Result<String, ApiError> {
    let titles = service
        .titles_for_item_ids(std::slice::from_ref(item_id))
        .await?;
    Ok(titles
        .get(item_id)
        .cloned()
        .unwrap_or_else(|| "download".to_owned()))
}

/// Enqueue a prepared copy. Returns immediately with the job's live state.
#[utoipa::path(
    post,
    path = "/api/v1/items/{id}/download",
    tag = "downloads",
    params(("id" = String, Path, description = "Media item ID")),
    request_body = DownloadRequest,
    responses(
        (status = 202, description = "Preparation queued", body = DownloadResponse),
        (status = 404, description = "Item or subtitle track not found"),
        (status = 409, description = "Item must be probed first", body = ErrorBody),
        (status = 413, description = "Per-user download quota exceeded", body = ErrorBody),
        (status = 422, description = "Invalid tier/codec or unburnable subtitle", body = ErrorBody),
        (status = 429, description = "The download queue is full", body = ErrorBody),
        (status = 507, description = "Not enough disk space", body = ErrorBody),
    )
)]
async fn request_download(
    State(service): State<DownloadService>,
    auth: AuthUser,
    Path(id): Path<String>,
    Json(body): Json<DownloadRequest>,
) -> Result<(StatusCode, Json<DownloadResponse>), ApiError> {
    if body.tier.as_ref().is_some_and(|tier| tier.len() > 32) {
        return Err(ApiError::UnprocessableEntity(
            "tier name must be at most 32 characters".into(),
        ));
    }
    if body
        .video_codec
        .as_ref()
        .is_some_and(|codec| codec.len() > 16)
    {
        return Err(ApiError::UnprocessableEntity(
            "codec name must be at most 16 characters".into(),
        ));
    }
    let subtitle_track_id = body
        .subtitle_track_id
        .as_deref()
        .map(SubtitleId::parse_str)
        .transpose()?;
    let view = service
        .request_download(
            &actor(&auth),
            ItemId::parse_str(&id)?,
            restriction(&auth).as_ref(),
            ServiceRequest {
                tier: body.tier,
                video_codec: body.video_codec,
                subtitle_track_id,
                hdr: body.hdr,
            },
        )
        .await?;
    let title = title_for(&service, &view.download.media_item_id).await?;
    Ok((
        StatusCode::ACCEPTED,
        Json(DownloadResponse::from_view(&view, &title)),
    ))
}

/// The item's download options: source file, quality ladder, codecs.
#[utoipa::path(
    get,
    path = "/api/v1/items/{id}/download/options",
    tag = "downloads",
    params(("id" = String, Path, description = "Media item ID")),
    responses(
        (status = 200, description = "Available download options", body = DownloadOptionsResponse),
        (status = 404, description = "Item not found", body = ErrorBody),
        (status = 422, description = "Invalid id", body = ErrorBody),
    )
)]
async fn download_options(
    State(service): State<DownloadService>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<Json<DownloadOptionsResponse>, ApiError> {
    let options = service
        .options(
            ItemId::parse_str(&id)?,
            restriction(&auth).as_ref(),
            Some((&auth.id(), auth.is_admin())),
        )
        .await?;
    Ok(Json(DownloadOptionsResponse::from_options(&options)))
}

/// Serve the original source file as an attachment, regardless of playability.
#[utoipa::path(
    get,
    path = "/api/v1/items/{id}/download/original",
    tag = "downloads",
    params(("id" = String, Path, description = "Media item ID")),
    responses(
        (status = 200, description = "Original file attachment"),
        (status = 404, description = "Item or source file not found", body = ErrorBody),
        (status = 422, description = "Invalid id", body = ErrorBody),
    )
)]
async fn serve_original(
    State(service): State<DownloadService>,
    auth: AuthUser,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let served = service
        .original_file(
            &actor(&auth),
            ItemId::parse_str(&id)?,
            restriction(&auth).as_ref(),
        )
        .await?;
    serve_file(
        &served.file_path,
        &served.filename,
        served.file_size,
        served.content_type,
        &headers,
    )
    .await
}

/// Serve a ready prepared copy.
#[utoipa::path(
    get,
    path = "/api/v1/downloads/{id}/file",
    tag = "downloads",
    params(("id" = String, Path, description = "Download record ID")),
    responses(
        (status = 200, description = "Prepared copy attachment"),
        (status = 404, description = "Download not found or expired"),
        (status = 409, description = "Download is still being prepared", body = ErrorBody),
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
        .get_download(
            auth.user.id.clone(),
            DownloadId::parse_str(&id)?,
            restriction(&auth).as_ref(),
            auth.is_admin(),
        )
        .await?;
    serve_file(
        &served.file_path,
        &served.filename,
        served.file_size,
        served.content_type,
        &headers,
    )
    .await
}

/// The caller's downloads, newest first, with live preparation state.
#[utoipa::path(
    get,
    path = "/api/v1/downloads",
    tag = "downloads",
    responses(
        (status = 200, description = "All downloads of the caller", body = [DownloadResponse]),
    )
)]
async fn list_downloads(
    State(service): State<DownloadService>,
    auth: AuthUser,
) -> Result<Json<Vec<DownloadResponse>>, ApiError> {
    own_downloads(&service, &auth, mariner_core::PageWindow::LEGACY_ALL)
        .await
        .map(Json)
}

/// One page of the caller's downloads.
#[utoipa::path(
    get,
    path = "/api/v1/downloads/page",
    tag = "downloads",
    params(PaginationParams),
    responses(
        (status = 200, description = "The caller's downloads", body = PageResponse<DownloadResponse>),
    )
)]
async fn list_downloads_page(
    State(service): State<DownloadService>,
    auth: AuthUser,
    Query(params): Query<PaginationParams>,
) -> Result<Json<PageResponse<DownloadResponse>>, ApiError> {
    let page = mariner_core::PageWindow::from(params);
    let rows = own_downloads(&service, &auth, page).await?;
    Ok(Json(PageResponse::from_rows(rows, page)))
}

async fn own_downloads(
    service: &DownloadService,
    auth: &AuthUser,
    page: mariner_core::PageWindow,
) -> Result<Vec<DownloadResponse>, ApiError> {
    let views = service
        .list_for_user(
            auth.user.id.clone(),
            restriction(auth).as_ref(),
            auth.is_admin(),
            page,
        )
        .await?;
    let item_ids: Vec<ItemId> = views
        .iter()
        .map(|view| view.download.media_item_id.clone())
        .collect();
    let titles = service.titles_for_item_ids(&item_ids).await?;
    Ok(views
        .iter()
        .map(|view| {
            let title = titles
                .get(&view.download.media_item_id)
                .map(String::as_str)
                .unwrap_or("download");
            DownloadResponse::from_view(view, title)
        })
        .collect())
}

/// Cancel a queued/running preparation. Idempotent for terminal jobs.
#[utoipa::path(
    post,
    path = "/api/v1/downloads/{id}/cancel",
    tag = "downloads",
    params(("id" = String, Path, description = "Download record ID")),
    responses(
        (status = 200, description = "Current download state", body = DownloadResponse),
        (status = 404, description = "Download not found", body = ErrorBody),
        (status = 409, description = "No active preparation to cancel", body = ErrorBody),
    )
)]
async fn cancel_download(
    State(service): State<DownloadService>,
    State(queue): State<QueueService>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<Json<DownloadResponse>, ApiError> {
    let download_id = DownloadId::parse_str(&id)?;
    let view = service
        .get_owned(
            auth.user.id.clone(),
            download_id.clone(),
            restriction(&auth).as_ref(),
            auth.is_admin(),
        )
        .await?;
    let Some(job_id) = view.download.job_id.clone() else {
        return Err(ApiError::Conflict(
            "this download has no active preparation".to_owned(),
        ));
    };
    queue
        .cancel(&job_id, Some(&auth.user.id), auth.is_admin())
        .await?;
    let view = service
        .get_owned(
            auth.user.id.clone(),
            download_id,
            restriction(&auth).as_ref(),
            auth.is_admin(),
        )
        .await?;
    let title = title_for(&service, &view.download.media_item_id).await?;
    // Announce the stop so the owner's other devices skip the poll backstop.
    service.announce_view(&view).await;
    Ok(Json(DownloadResponse::from_view(&view, &title)))
}

/// Retry a failed/cancelled preparation in place.
#[utoipa::path(
    post,
    path = "/api/v1/downloads/{id}/retry",
    tag = "downloads",
    params(("id" = String, Path, description = "Download record ID")),
    responses(
        (status = 200, description = "Current download state", body = DownloadResponse),
        (status = 404, description = "Download not found", body = ErrorBody),
        (status = 409, description = "The download is already ready or not retryable", body = ErrorBody),
    )
)]
async fn retry_download(
    State(service): State<DownloadService>,
    State(queue): State<QueueService>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<Json<DownloadResponse>, ApiError> {
    let download_id = DownloadId::parse_str(&id)?;
    let view = service
        .get_owned(
            auth.user.id.clone(),
            download_id.clone(),
            restriction(&auth).as_ref(),
            auth.is_admin(),
        )
        .await?;
    if view.download.ready_at.is_some() {
        return Err(ApiError::Conflict(
            "this download is already ready".to_owned(),
        ));
    }
    let Some(job_id) = view.download.job_id.clone() else {
        return Err(ApiError::Conflict(
            "this download has no preparation to retry".to_owned(),
        ));
    };
    queue
        .retry(&job_id, Some(&auth.user.id), auth.is_admin())
        .await?;
    let view = service
        .get_owned(
            auth.user.id.clone(),
            download_id,
            restriction(&auth).as_ref(),
            auth.is_admin(),
        )
        .await?;
    let title = title_for(&service, &view.download.media_item_id).await?;
    // Announce the retry so the owner's other devices leave the failed state.
    service.announce_view(&view).await;
    Ok(Json(DownloadResponse::from_view(&view, &title)))
}

/// Cancel (if needed) and remove a download and its artifact.
#[utoipa::path(
    delete,
    path = "/api/v1/downloads/{id}",
    tag = "downloads",
    params(("id" = String, Path, description = "Download record ID")),
    responses(
        (status = 204, description = "Download deleted"),
        (status = 404, description = "Download not found"),
        (status = 422, description = "Invalid id", body = ErrorBody),
    )
)]
async fn delete_download(
    State(service): State<DownloadService>,
    State(queue): State<QueueService>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    let download_id = DownloadId::parse_str(&id)?;
    let view = match service
        .get_owned(
            auth.user.id.clone(),
            download_id.clone(),
            restriction(&auth).as_ref(),
            auth.is_admin(),
        )
        .await
    {
        Ok(view) => view,
        // Already gone (another client or retention): DELETE is idempotent, return 204.
        Err(
            DownloadServiceError::DownloadNotFound(_) | DownloadServiceError::DownloadExpired(_),
        ) => {
            return Ok(StatusCode::NO_CONTENT);
        }
        Err(error) => return Err(error.into()),
    };
    if let Some(job_id) = view.download.job_id.as_ref() {
        let _ = queue
            .cancel(job_id, Some(&auth.user.id), auth.is_admin())
            .await;
    }
    // The row can vanish after `get_owned`; DELETE is idempotent, no row means done.
    let deleted = if auth.is_admin() {
        service.delete_download_admin(download_id).await
    } else {
        service
            .delete_download(auth.user.id.clone(), download_id)
            .await
    };
    match deleted {
        Ok(_) => {}
        Err(
            DownloadServiceError::DownloadNotFound(_) | DownloadServiceError::DownloadExpired(_),
        ) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Every download across all users (expired included). Admin only.
#[utoipa::path(
    get,
    path = "/api/v1/admin/downloads",
    tag = "downloads",
    responses(
        (status = 200, description = "All downloads with owning user", body = [AdminDownloadResponse]),
        (status = 403, description = "Admin only", body = ErrorBody),
    )
)]
async fn list_admin_downloads(
    State(service): State<DownloadService>,
    auth: AuthUser,
) -> Result<Json<Vec<AdminDownloadResponse>>, ApiError> {
    admin_downloads(&service, &auth, mariner_core::PageWindow::LEGACY_ALL)
        .await
        .map(Json)
}

/// One page of downloads across all users. Admin only.
#[utoipa::path(
    get,
    path = "/api/v1/admin/downloads/page",
    tag = "downloads",
    params(PaginationParams),
    responses(
        (status = 200, description = "All downloads with owning user", body = PageResponse<AdminDownloadResponse>),
        (status = 403, description = "Admin only", body = ErrorBody),
    )
)]
async fn list_admin_downloads_page(
    State(service): State<DownloadService>,
    auth: AuthUser,
    Query(params): Query<PaginationParams>,
) -> Result<Json<PageResponse<AdminDownloadResponse>>, ApiError> {
    let page = mariner_core::PageWindow::from(params);
    let rows = admin_downloads(&service, &auth, page).await?;
    Ok(Json(PageResponse::from_rows(rows, page)))
}

async fn admin_downloads(
    service: &DownloadService,
    auth: &AuthUser,
    page: mariner_core::PageWindow,
) -> Result<Vec<AdminDownloadResponse>, ApiError> {
    require_admin(auth)?;
    let downloads = service.list_all_admin(page).await?;
    let paths: Vec<Option<std::path::PathBuf>> = downloads
        .iter()
        .map(|download| download.file_path.as_ref().map(std::path::PathBuf::from))
        .collect();
    let exists = tokio::task::spawn_blocking(move || {
        paths
            .iter()
            .map(|path| path.as_ref().is_some_and(|path| path.is_file()))
            .collect::<Vec<bool>>()
    })
    .await
    .map_err(|e| ApiError::Internal(format!("stat task failed: {e}")))?;

    let item_ids: Vec<ItemId> = downloads
        .iter()
        .map(|download| download.media_item_id.clone())
        .collect();
    let titles = service.titles_for_item_ids(&item_ids).await?;
    Ok(downloads
        .iter()
        .zip(exists)
        .map(|(download, file_exists)| {
            let title = titles
                .get(&download.media_item_id)
                .map(String::as_str)
                .unwrap_or("untitled");
            AdminDownloadResponse::from_download(download, title, file_exists)
        })
        .collect())
}

/// Delete any download (owner check bypassed) and its artifact. Admin only.
#[utoipa::path(
    delete,
    path = "/api/v1/admin/downloads/{id}",
    tag = "downloads",
    params(("id" = String, Path, description = "Download record ID")),
    responses(
        (status = 204, description = "Download deleted"),
        (status = 404, description = "Download not found"),
        (status = 403, description = "Admin only", body = ErrorBody),
    )
)]
async fn delete_admin_download(
    State(service): State<DownloadService>,
    State(queue): State<QueueService>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    require_admin(&auth)?;
    let download_id = DownloadId::parse_str(&id)?;
    let view = match service
        .get_owned(auth.user.id.clone(), download_id.clone(), None, true)
        .await
    {
        Ok(view) => view,
        Err(
            DownloadServiceError::DownloadNotFound(_) | DownloadServiceError::DownloadExpired(_),
        ) => {
            return Ok(StatusCode::NO_CONTENT);
        }
        Err(error) => return Err(error.into()),
    };
    if let Some(job_id) = view.download.job_id.as_ref() {
        let _ = queue.cancel(job_id, Some(&auth.user.id), true).await;
    }
    match service.delete_download_admin(download_id).await {
        Ok(_) => {}
        Err(
            DownloadServiceError::DownloadNotFound(_) | DownloadServiceError::DownloadExpired(_),
        ) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    mod tickets;
    use super::*;
    use crate::test_helpers::{authenticated_test_state, body_json};
    use axum::body::Body;
    use axum::http::Request;
    use mariner_core::LibraryType;
    use mariner_core::models::{NewDownload, download as download_repo};
    use mariner_core::test_support::{now_secs, seed_library, seed_media_item, seed_user};
    use tower::util::ServiceExt;

    /// Seed a media item + (optionally) a prepared download row.
    async fn seed_item(
        db: &mariner_core::test_support::TestDb,
        name: &str,
    ) -> (ItemId, tempfile::TempDir) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join(format!("{name}.mkv"));
        std::fs::write(&path, b"source bytes").expect("write");
        let lib = seed_library(&db.handle, &format!("dl_{name}"), LibraryType::Movie, "").await;
        let item = seed_media_item(&db.handle, &lib.id, &path.to_string_lossy()).await;
        (item.id, dir)
    }

    async fn seed_download(
        db: &mariner_core::test_support::TestDb,
        user_id: mariner_core::UserId,
        item_id: ItemId,
        ready: bool,
    ) -> (DownloadId, tempfile::TempDir) {
        let now = now_secs();
        let dir = tempfile::tempdir().expect("tempdir");
        let file = dir.path().join("copy.mp4");
        if ready {
            std::fs::write(&file, b"prepared bytes").expect("write");
        }
        let id = DownloadId::new();
        download_repo::insert(
            &db.handle,
            &NewDownload {
                id: id.clone(),
                user_id,
                media_item_id: item_id,
                job_id: None,
                device_id: None,
                device_label: Some("Chrome · Linux".to_owned()),
                requested_session_id: None,
                tier_name: "720p".to_owned(),
                width: 1280,
                height: 720,
                video_bitrate_kbps: 2800,
                container: "mp4".to_owned(),
                video_codec: "h264".to_owned(),
                audio_codec: "aac".to_owned(),
                subtitle_track_id: None,
                hdr: false,
                delivered_mode: "sdr".to_owned(),
                rendition_hash: "hash".to_owned(),
                estimated_bytes: 1024,
                created_at: now,
                expires_at: now + 86_400,
            },
        )
        .await
        .expect("insert download");
        if ready {
            download_repo::mark_ready(
                &db.handle,
                &id,
                &file.to_string_lossy(),
                14,
                now,
                now + 86_400,
            )
            .await
            .expect("mark ready");
        }
        (id, dir)
    }

    #[tokio::test]
    async fn request_without_auth_is_401() {
        let db = mariner_core::test_support::test_db().await;
        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
        let app = router().with_state(state);
        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/items/00000000-0000-4000-8000-000000000000/download")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"tier":"720p"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn request_for_a_missing_item_is_404() {
        let (state, token, _db) = authenticated_test_state().await;
        let app = router().with_state(state);
        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/items/00000000-0000-4000-8000-000000000000/download")
                    .header("content-type", "application/json")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::from(r#"{"tier":"720p"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn options_list_the_ladder_and_the_original_file() {
        let (state, token, db) = authenticated_test_state().await;
        let (item_id, _dir) = seed_item(&db, "options").await;
        let app = router().with_state(state);
        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/items/{item_id}/download/options"))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        let names: Vec<&str> = body["tiers"]
            .as_array()
            .expect("tiers")
            .iter()
            .map(|tier| tier["name"].as_str().expect("name"))
            .collect();
        assert!(names.contains(&"720p"));
        assert_eq!(body["original"]["filename"], "options.mkv");
        // H.264 is always offerable.
        assert!(
            body["codecs"]
                .as_array()
                .expect("codecs")
                .iter()
                .any(|codec| codec["video_codec"] == "h264")
        );
    }

    #[tokio::test]
    async fn original_passthrough_is_an_attachment_with_range_support() {
        let (state, token, db) = authenticated_test_state().await;
        let (item_id, _dir) = seed_item(&db, "original").await;
        let app = router().with_state(state);
        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/items/{item_id}/download/original"))
                    .header("cookie", format!("mariner_session={token}"))
                    .header("range", "bytes=0-5")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::PARTIAL_CONTENT);
        let disposition = res
            .headers()
            .get("content-disposition")
            .and_then(|value| value.to_str().ok())
            .unwrap_or("");
        assert!(
            disposition.starts_with("attachment; filename=\"original.mkv\""),
            "got {disposition}"
        );
    }

    #[tokio::test]
    async fn serving_a_preparation_that_is_not_ready_is_409() {
        let (state, _token, db) = authenticated_test_state().await;
        let (item_id, _dir) = seed_item(&db, "not_ready").await;
        let user = seed_user(&db.handle, "dl-admin", true).await;
        let token = state
            .auth_service
            .create_session(user.id.clone())
            .await
            .expect("session");
        let (download_id, _copy_dir) = seed_download(&db, user.id, item_id, false).await;
        let app = router().with_state(state);
        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/downloads/{download_id}/file"))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::CONFLICT);
    }

    #[tokio::test]
    async fn serving_a_ready_copy_returns_the_attachment() {
        let (state, _token, db) = authenticated_test_state().await;
        let (item_id, _dir) = seed_item(&db, "ready").await;
        let user = seed_user(&db.handle, "dl-admin", true).await;
        let token = state
            .auth_service
            .create_session(user.id.clone())
            .await
            .expect("session");
        let (download_id, _copy_dir) = seed_download(&db, user.id, item_id, true).await;
        let app = router().with_state(state);
        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/downloads/{download_id}/file"))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(
            res.headers()
                .get("content-type")
                .and_then(|value| value.to_str().ok()),
            Some("video/mp4")
        );
    }

    #[tokio::test]
    async fn a_stranger_cannot_serve_someone_elses_download() {
        let (state, _token, db) = authenticated_test_state().await;
        let (item_id, _dir) = seed_item(&db, "owned").await;
        let owner = seed_user(&db.handle, "file-owner", true).await;
        let (download_id, _copy_dir) = seed_download(&db, owner.id, item_id, true).await;
        let stranger = seed_user(&db.handle, "stranger", false).await;
        let stranger_token = state
            .auth_service
            .create_session(stranger.id)
            .await
            .expect("session");
        let app = router().with_state(state);
        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/downloads/{download_id}/file"))
                    .header("cookie", format!("mariner_session={stranger_token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn deleting_an_already_removed_download_is_idempotent() {
        let (state, _token, db) = authenticated_test_state().await;
        let (item_id, _dir) = seed_item(&db, "delete-stale").await;
        let user = seed_user(&db.handle, "dl-delete", true).await;
        let token = state
            .auth_service
            .create_session(user.id.clone())
            .await
            .expect("session");
        let (download_id, _copy_dir) = seed_download(&db, user.id, item_id, true).await;
        let app = router().with_state(state);

        // The second delete is a stale UI row and must still return 204, not 404.
        for attempt in 0..2 {
            let res = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method("DELETE")
                        .uri(format!("/api/v1/downloads/{download_id}"))
                        .header("cookie", format!("mariner_session={token}"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(res.status(), StatusCode::NO_CONTENT, "delete #{attempt}");
        }
    }

    #[tokio::test]
    async fn list_serializes_never_expiry_as_null() {
        let (state, _token, db) = authenticated_test_state().await;
        let (item_id, _dir) = seed_item(&db, "never").await;
        let user = seed_user(&db.handle, "dl-never", true).await;
        let token = state
            .auth_service
            .create_session(user.id.clone())
            .await
            .expect("session");
        let (download_id, _copy_dir) = seed_download(&db, user.id, item_id, true).await;
        db.handle
            .update(
                mariner_core::WritePriority::Low,
                mariner_core::TableName::Downloads,
                vec!["expires_at"],
                vec![mariner_core::SqlValue::integer(i64::MAX)],
                vec!["id"],
                vec![mariner_core::SqlValue::text(download_id.to_string())],
            )
            .await
            .expect("set never");

        let app = router().with_state(state);
        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/downloads/page")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        let rows = body["items"].as_array().expect("array");
        assert_eq!(rows.len(), 1);
        assert!(
            rows[0]["expires_at"].is_null(),
            "never-expiry must serialize as null, not i64::MAX"
        );
    }

    #[tokio::test]
    async fn list_returns_the_live_status() {
        let (state, _token, db) = authenticated_test_state().await;
        let (item_id, _dir) = seed_item(&db, "list").await;
        let user = seed_user(&db.handle, "dl-list-admin", true).await;
        let token = state
            .auth_service
            .create_session(user.id.clone())
            .await
            .expect("session");
        let (download_id, _copy_dir) = seed_download(&db, user.id, item_id, false).await;
        let app = router().with_state(state);
        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/downloads/page")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        let rows = body["items"].as_array().expect("array");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["id"], download_id.to_string());
        assert_eq!(rows[0]["status"], "queued");
        assert_eq!(rows[0]["container"], "mp4");
        assert_eq!(rows[0]["device_label"], "Chrome · Linux");
    }
}
