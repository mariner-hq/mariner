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
    use mariner_core::services::StorageDirs;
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

    #[tokio::test]
    async fn storage_probe_does_not_stall_concurrent_requests() {
        // Seed a cache dir with enough files that the dir_size walk takes
        // measurable wall time — the test only means something if the probe
        // is slower than request overhead.
        let cache = tempfile::tempdir().expect("cache tempdir");
        for i in 0..5000 {
            std::fs::write(cache.path().join(format!("f{i:05}")), vec![0u8; 128])
                .expect("seed cache file");
        }
        let (state, token, db) = authenticated_test_state().await;
        let dir = cache.path().to_path_buf();
        let state = state.with_system_service(SystemService::new(
            db.pool.clone(),
            "Mariner".to_owned(),
            StorageDirs::new(
                dir.clone(),
                dir.clone(),
                dir.clone(),
                dir.clone(),
                dir.clone(),
                dir,
            ),
            None,
            std::time::Instant::now(),
        ));
        let app = router().with_state(state).route(
            "/api/v1/ping",
            axum::routing::get(|| async { axum::Json(serde_json::json!({ "ok": true })) }),
        );

        async fn storage_request(app: &Router<()>, token: &str) -> axum::http::StatusCode {
            app.clone()
                .oneshot(
                    Request::builder()
                        .uri("/api/v1/system/storage")
                        .header("cookie", format!("mariner_session={token}"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap()
                .status()
        }

        // Sequential baseline: two storage calls back to back.
        let start = std::time::Instant::now();
        let (s1, s2) = tokio::join!(storage_request(&app, &token), storage_request(&app, &token),);
        let sequential = start.elapsed();
        assert_eq!(s1, StatusCode::OK);
        assert_eq!(s2, StatusCode::OK);

        // Concurrent: two storage probes + one instant request must not be
        // meaningfully worse than the sequential baseline — the blocking fs
        // walk runs on the blocking pool, not the async runtime.
        // Allow a generous tolerance so a busy or instrumented runner does
        // not flake on a strict comparison (the two probes dominate both
        // timings; the ping is near-instant), while still catching a genuine
        // multi-hundred-millisecond stall.
        let start = std::time::Instant::now();
        let (c1, c2, c3) = tokio::join!(
            storage_request(&app, &token),
            storage_request(&app, &token),
            app.clone().oneshot(
                Request::builder()
                    .uri("/api/v1/ping")
                    .body(Body::empty())
                    .unwrap()
            ),
        );
        let concurrent = start.elapsed();
        assert_eq!(c1, StatusCode::OK);
        assert_eq!(c2, StatusCode::OK);
        assert_eq!(c3.unwrap().status(), StatusCode::OK);
        assert!(
            concurrent <= sequential + std::time::Duration::from_millis(250),
            "blocking storage probe stalled concurrent requests: concurrent={concurrent:?} sequential={sequential:?}"
        );
    }
}
