//! System endpoints — server identity, counters, and storage footprint.
//!
//! All admin-gated. The filesystem probes (`dir_size`, `disk_usage`) are
//! blocking, so they run inside `spawn_blocking`.

use crate::error::ApiError;
use crate::middleware::{require_admin, AuthUser};
use crate::routes::dto::{
    CacheUsageResponse, DiskUsageResponse, LibraryStorageResponse, OidcStatusResponse,
    StorageResponse, SystemCountsResponse, SystemInfoResponse,
};
use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use mariner_core::services::SystemService;
use std::path::PathBuf;

/// Routes for `/api/v1/system/*`.
pub fn router() -> Router<crate::AppState> {
    Router::new()
        .route("/api/v1/system/info", get(get_system_info))
        .route("/api/v1/system/storage", get(get_system_storage))
}

/// Server identity + aggregate counters. Admin only.
#[utoipa::path(
    get,
    path = "/api/v1/system/info",
    tag = "system",
    responses(
        (status = 200, description = "Server info and counters", body = SystemInfoResponse),
        (status = 401, description = "Authentication required"),
        (status = 403, description = "Admin only"),
    )
)]
async fn get_system_info(
    State(service): State<SystemService>,
    auth: AuthUser,
) -> Result<Json<SystemInfoResponse>, ApiError> {
    require_admin(&auth)?;

    let counts = service.counts().await?;
    let hostname = match std::env::var("HOSTNAME").ok().filter(|h| !h.is_empty()) {
        Some(h) => h,
        // Async read — never block the runtime on a filesystem hit.
        None => tokio::fs::read_to_string("/etc/hostname")
            .await
            .ok()
            .map(|s| s.trim().to_owned())
            .unwrap_or_else(|| "unknown".to_owned()),
    };

    Ok(Json(SystemInfoResponse::new(
        SystemService::version().to_owned(),
        service.server_name().to_owned(),
        std::env::consts::OS.to_owned(),
        std::env::consts::ARCH.to_owned(),
        hostname,
        service.uptime_seconds(),
        SystemCountsResponse::from_counts(&counts),
        service.oidc_status().map(OidcStatusResponse::from_status),
    )))
}

/// Storage footprint: per-library bytes, cache sizes, disk usage. Admin only.
#[utoipa::path(
    get,
    path = "/api/v1/system/storage",
    tag = "system",
    responses(
        (status = 200, description = "Storage report", body = StorageResponse),
        (status = 401, description = "Authentication required"),
        (status = 403, description = "Admin only"),
    )
)]
async fn get_system_storage(
    State(service): State<SystemService>,
    auth: AuthUser,
) -> Result<Json<StorageResponse>, ApiError> {
    require_admin(&auth)?;

    let libraries = service.library_storage().await?;
    let cache_dirs = service.cache_dirs();
    let data_dir: PathBuf = service.data_dir().to_path_buf();

    let total_present_bytes = libraries.iter().map(|l| l.present_bytes).sum();
    let total_missing_items = libraries.iter().map(|l| l.missing_count).sum();

    // Blocking fs work in one spawn_blocking pass: cache dir sizes
    // + disk usage for the data dir. Never per-directory blocking stats
    // inside the async handler.
    let fs_result = tokio::task::spawn_blocking(move || {
        let caches: Vec<CacheUsageResponse> = cache_dirs
            .iter()
            .map(|c| {
                CacheUsageResponse::new(
                    c.name,
                    &c.path,
                    mariner_core::system::dir_size(&c.path).unwrap_or(0),
                )
            })
            .collect();
        let data = mariner_core::system::disk_usage(&data_dir)
            .map(|d| DiskUsageResponse::from_usage(&data_dir, &d));
        (caches, data)
    })
    .await
    .map_err(|e| ApiError::Internal(format!("storage probe task failed: {e}")))?;

    let (caches, data_disk) = fs_result;

    Ok(Json(StorageResponse::new(
        libraries
            .iter()
            .map(LibraryStorageResponse::from_storage)
            .collect(),
        caches,
        data_disk,
        total_present_bytes,
        total_missing_items,
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_helpers::authenticated_test_state;
    use crate::test_helpers::body_json;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use mariner_core::test_support::seed_user;
    use tower::util::ServiceExt;

    #[tokio::test]
    async fn system_info_is_admin_only() {
        let (state, token, _db) = authenticated_test_state().await;
        let standard = seed_user(&_db.handle, "standard", false).await;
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
                    .uri("/api/v1/system/info")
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
                    .uri("/api/v1/system/info")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["server_name"], "Mariner");
        assert!(!body["version"].as_str().unwrap().is_empty());
        assert_eq!(body["counts"]["users"], 2);
        assert_eq!(body["counts"]["libraries"], 0);
        assert_eq!(body["counts"]["items"], 0);
        assert!(body["uptime_seconds"].as_u64().is_some());
    }

    #[tokio::test]
    async fn system_storage_is_admin_only_and_reports_cache_dirs() {
        let (state, token, _db) = authenticated_test_state().await;
        let standard = seed_user(&_db.handle, "standard", false).await;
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
                    .uri("/api/v1/system/storage")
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
                    .uri("/api/v1/system/storage")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["libraries"].as_array().unwrap().len(), 0);
        assert_eq!(body["caches"].as_array().unwrap().len(), 5);
        assert_eq!(body["total_present_bytes"], 0);
    }

    /// The admin counters used to fan out eleven concurrent reads. With the
    /// production pool capped at four, thirty-two simultaneous pages must all
    /// queue and complete instead of exhausting the pool or 5xx-ing.
    #[tokio::test]
    async fn concurrent_admin_counts_do_not_exhaust_the_read_pool() {
        let (state, token, _db) = authenticated_test_state().await;
        let app = router().with_state(state);

        let mut handles = Vec::new();
        let requests = mariner_core::MAX_CONCURRENT_READS_PER_REQUEST * 16;
        for _ in 0..requests {
            let app = app.clone();
            let token = token.clone();
            handles.push(tokio::spawn(async move {
                app.oneshot(
                    Request::builder()
                        .uri("/api/v1/system/info")
                        .header("cookie", format!("mariner_session={token}"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap()
                .status()
            }));
        }

        for handle in handles {
            assert_eq!(
                handle.await.unwrap(),
                StatusCode::OK,
                "concurrent admin counts must share the read pool without failing"
            );
        }
    }
}
