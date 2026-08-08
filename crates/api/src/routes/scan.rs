//! Scan orchestration endpoints (MAR-101).
//!
//! `POST /libraries/{id}/scan` starts the walk → probe → enrich → trickplay
//! pipeline in the background and returns 202 immediately; live progress
//! arrives over the SSE stream (`/events`) as `scan.started`,
//! `scan.walk_progress`, `probe.batch_progress`, `enrichment.progress` and
//! `scan.completed`. `POST /libraries/{id}/scan/cancel` requests a
//! cooperative stop (takes effect at the next phase boundary).

use crate::error::ApiError;
use crate::middleware::{require_admin, AuthUser};
use crate::routes::dto::ScanAcceptedResponse;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::post;
use axum::{Json, Router};
use mariner_core::domain::LibraryId;
use mariner_core::scanner::ScanOrchestratorService;
use mariner_core::services::LibraryService;

// Used in #[utoipa::path] — not referenced in non-macro Rust code.
#[allow(unused_imports)]
use crate::error::ErrorBody;

/// Routes for scan orchestration under the libraries resource.
pub fn router() -> Router<crate::AppState> {
    Router::new()
        .route("/api/v1/libraries/:id/scan", post(start_scan))
        .route("/api/v1/libraries/:id/scan/cancel", post(cancel_scan))
}

/// Start a scan pipeline for a library (admin only, MAR-101).
///
/// Returns 202 as soon as the pipeline is registered — progress is streamed
/// over the SSE endpoint. A second start while one is running returns 409.
#[utoipa::path(
    post,
    path = "/api/v1/libraries/{id}/scan",
    tag = "libraries",
    responses(
        (status = 202, description = "Scan started — progress is streamed over /api/v1/events", body = ScanAcceptedResponse),
        (status = 401, description = "Unauthorized", body = ErrorBody),
        (status = 403, description = "Forbidden — admin role required", body = ErrorBody),
        (status = 404, description = "Library not found", body = ErrorBody),
        (status = 409, description = "A scan is already running for this library", body = ErrorBody),
        (status = 422, description = "Library path is not set", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    )
)]
pub async fn start_scan(
    State(orchestrator): State<ScanOrchestratorService>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<(StatusCode, Json<ScanAcceptedResponse>), ApiError> {
    require_admin(&auth)?;
    let library_id = LibraryId::parse_str(&id)?;
    orchestrator.start(library_id.clone()).await?;
    Ok((
        StatusCode::ACCEPTED,
        Json(ScanAcceptedResponse {
            library_id: library_id.to_string(),
        }),
    ))
}

/// Request cancellation of a running scan (admin only, MAR-101).
///
/// Cancellation is cooperative: the pipeline stops at the next phase boundary
/// (or inside the enrichment loop). Already-scanned items persist.
#[utoipa::path(
    post,
    path = "/api/v1/libraries/{id}/scan/cancel",
    tag = "libraries",
    responses(
        (status = 202, description = "Cancellation requested"),
        (status = 401, description = "Unauthorized", body = ErrorBody),
        (status = 403, description = "Forbidden — admin role required", body = ErrorBody),
        (status = 404, description = "Library not found", body = ErrorBody),
        (status = 409, description = "No scan is running for this library", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    )
)]
pub async fn cancel_scan(
    State(library_service): State<LibraryService>,
    State(orchestrator): State<ScanOrchestratorService>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    require_admin(&auth)?;
    let library_id = LibraryId::parse_str(&id)?;
    // 404 before "not running" — a scan can't be running for a library that
    // does not exist.
    let _ = library_service.get_by_id(library_id.clone(), None).await?;
    orchestrator.cancel(&library_id)?;
    Ok(StatusCode::ACCEPTED)
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use http_body_util::BodyExt;
    use mariner_core::models::media_item;
    use mariner_core::models::LibraryType;
    use mariner_core::services::LibraryService;
    use mariner_core::test_support;
    use sqlx::SqlitePool;
    use std::fs;
    use tower::util::ServiceExt;

    /// File-backed state (a spawned scan task shares the DB — in-memory pools
    /// are per-connection and would hand it an empty database). Returns the
    /// pool + its temp-dir guard so tests can seed/poll while the scan runs.
    async fn file_state() -> (crate::AppState, String, SqlitePool, tempfile::TempDir) {
        let (pool, db_dir) = test_support::test_pool_file().await;
        let state = crate::AppState::new(pool.clone(), None);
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
        (state, token, pool, db_dir)
    }

    /// Create a library with `file_count` movie files, returning (id, dir).
    async fn seed_scan_library(
        pool: &SqlitePool,
        file_count: usize,
    ) -> (mariner_core::domain::LibraryId, tempfile::TempDir) {
        let dir = tempfile::tempdir().expect("temp dir");
        for i in 0..file_count {
            fs::write(dir.path().join(format!("movie_{i:04}.mkv")), b"x").expect("write");
        }
        let created = LibraryService::new(pool.clone())
            .create(
                "Movies".into(),
                LibraryType::Movie,
                dir.path().to_string_lossy().into_owned(),
            )
            .await
            .expect("create library");
        (created.library.id, dir)
    }

    async fn post_scan(state: &crate::AppState, token: &str, id: &str) -> axum::response::Response {
        router()
            .with_state(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1/libraries/{id}/scan"))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap()
    }

    async fn post_cancel(
        state: &crate::AppState,
        token: &str,
        id: &str,
    ) -> axum::response::Response {
        router()
            .with_state(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1/libraries/{id}/scan/cancel"))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap()
    }

    async fn body_json(response: axum::response::Response) -> serde_json::Value {
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        serde_json::from_slice(&bytes).unwrap()
    }

    #[tokio::test]
    async fn start_scan_returns_202_and_populates_the_library() {
        let (state, token, pool, _db_dir) = file_state().await;
        let (lib_id, _dir) = seed_scan_library(&pool, 3).await;
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1/libraries/{}/scan", lib_id))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::ACCEPTED);
        let body = body_json(res).await;
        assert_eq!(body["library_id"], lib_id.to_string());

        // Wait for the background pipeline to insert the files.
        let mut count = 0i64;
        for _ in 0..100 {
            let preloads = media_item::find_scan_preload_by_library_id(&pool, lib_id.clone())
                .await
                .expect("preload");
            count = preloads.len() as i64;
            if count == 3 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        assert_eq!(count, 3, "scan should insert the media files");
    }

    #[tokio::test]
    async fn start_scan_while_running_returns_409() {
        let (state, token, pool, _db_dir) = file_state().await;
        // Enough files that the first walk cannot finish between two
        // sequential in-process HTTP calls (registry entry still held).
        let (lib_id, _dir) = seed_scan_library(&pool, 3_000).await;
        let app = router().with_state(state.clone());

        let first = app.clone().oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/libraries/{}/scan", lib_id))
                .header("cookie", format!("mariner_session={token}"))
                .body(Body::empty())
                .unwrap(),
        );
        let first = first.await.unwrap();
        assert_eq!(first.status(), StatusCode::ACCEPTED);

        let second = post_scan(&state, &token, &lib_id.to_string()).await;
        assert_eq!(second.status(), StatusCode::CONFLICT);
        let body = body_json(second).await;
        assert_eq!(body["code"], "conflict");
    }

    #[tokio::test]
    async fn start_scan_missing_library_returns_404() {
        let (state, token, _pool, _db_dir) = file_state().await;
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/libraries/00000000-0000-4000-8000-000000000000/scan")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn start_scan_unset_path_returns_422() {
        let (state, token, pool, _db_dir) = file_state().await;
        // Pre-1.0 style row: no path.
        let t = test_support::now_secs();
        let lib = mariner_core::models::library::insert(
            &pool,
            &mariner_core::models::NewLibrary {
                name: "No Path".into(),
                r#type: LibraryType::Movie,
                path: String::new(),
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert");
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1/libraries/{}/scan", lib.id))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let body = body_json(res).await;
        assert_eq!(body["code"], "unprocessable_entity");
    }

    #[tokio::test]
    async fn start_scan_requires_admin_403() {
        let (state, _token, pool, _db_dir) = file_state().await;
        let user = state
            .user_service
            .create_user("viewer", "password", None, false)
            .await
            .expect("create standard user");
        let viewer_token = state
            .auth_service
            .create_session(user.id)
            .await
            .expect("create session");
        let (lib_id, _dir) = seed_scan_library(&pool, 1).await;
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1/libraries/{}/scan", lib_id))
                    .header("cookie", format!("mariner_session={viewer_token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::FORBIDDEN);
        let body = body_json(res).await;
        assert_eq!(body["code"], "forbidden");
    }

    #[tokio::test]
    async fn cancel_scan_returns_202_when_running() {
        let (state, token, pool, _db_dir) = file_state().await;
        let (lib_id, _dir) = seed_scan_library(&pool, 3_000).await;
        let app = router().with_state(state.clone());

        let start = app.clone().oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/libraries/{}/scan", lib_id))
                .header("cookie", format!("mariner_session={token}"))
                .body(Body::empty())
                .unwrap(),
        );
        assert_eq!(start.await.unwrap().status(), StatusCode::ACCEPTED);

        let cancel = post_cancel(&state, &token, &lib_id.to_string()).await;
        assert_eq!(cancel.status(), StatusCode::ACCEPTED);
    }

    #[tokio::test]
    async fn cancel_scan_returns_409_when_nothing_running() {
        let (state, token, pool, _db_dir) = file_state().await;
        let (lib_id, _dir) = seed_scan_library(&pool, 1).await;
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1/libraries/{}/scan/cancel", lib_id))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::CONFLICT);
        let body = body_json(res).await;
        assert_eq!(body["code"], "conflict");
    }

    #[tokio::test]
    async fn cancel_scan_missing_library_returns_404() {
        let (state, token, _pool, _db_dir) = file_state().await;
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/libraries/00000000-0000-4000-8000-000000000000/scan/cancel")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn cancel_scan_requires_admin_403() {
        let (state, _token, pool, _db_dir) = file_state().await;
        let user = state
            .user_service
            .create_user("viewer", "password", None, false)
            .await
            .expect("create standard user");
        let viewer_token = state
            .auth_service
            .create_session(user.id)
            .await
            .expect("create session");
        let (lib_id, _dir) = seed_scan_library(&pool, 1).await;
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1/libraries/{}/scan/cancel", lib_id))
                    .header("cookie", format!("mariner_session={viewer_token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::FORBIDDEN);
    }
}
