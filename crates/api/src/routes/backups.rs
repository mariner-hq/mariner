//! Backup endpoints — create, list, download, delete, restore.
//!
//! Create completes synchronously (201); restore is async: it writes the
//! boot-time marker and returns 202 with `restart_required: true`.

use crate::error::ApiError;
use crate::error::ErrorBody;
use crate::middleware::{require_admin, AuthUser};
use crate::routes::dto::{BackupResponse, RestoreAcceptedResponse};
use crate::routes::serve::serve_file;
use axum::extract::{Path as AxumPath, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{delete, get};
use axum::{Json, Router};
use mariner_core::domain::BackupId;
use mariner_core::services::{BackupError, BackupService};

/// Routes for `/api/v1/backups`.
pub fn router() -> Router<crate::AppState> {
    Router::new()
        .route("/api/v1/backups", get(list_backups).post(create_backup))
        .route(
            "/api/v1/backups/:id",
            delete(delete_backup).get(download_backup),
        )
        .route(
            "/api/v1/backups/:id/restore",
            axum::routing::post(restore_backup),
        )
}

fn file_name_of(path: &std::path::Path) -> String {
    path.file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("backup.db")
        .to_owned()
}

/// List every backup, newest first. Admin only.
#[utoipa::path(
    get,
    path = "/api/v1/backups",
    tag = "backups",
    responses(
        (status = 200, description = "Backup list", body = Vec<BackupResponse>),
        (status = 401, description = "Authentication required"),
        (status = 403, description = "Admin only"),
    )
)]
async fn list_backups(
    State(service): State<BackupService>,
    auth: AuthUser,
) -> Result<Json<Vec<BackupResponse>>, ApiError> {
    require_admin(&auth)?;
    let backups = service.list().await?;
    Ok(Json(
        backups.iter().map(BackupResponse::from_backup).collect(),
    ))
}

/// Create a backup (synchronous snapshot + row). Admin only.
#[utoipa::path(
    post,
    path = "/api/v1/backups",
    tag = "backups",
    responses(
        (status = 201, description = "Backup created", body = BackupResponse),
        (status = 401, description = "Authentication required"),
        (status = 403, description = "Admin only"),
        (status = 500, description = "Backup failed", body = ErrorBody),
    )
)]
async fn create_backup(
    State(service): State<BackupService>,
    auth: AuthUser,
) -> Result<(StatusCode, Json<BackupResponse>), ApiError> {
    require_admin(&auth)?;
    let backup = service.create(auth.id()).await?;
    Ok((
        StatusCode::CREATED,
        Json(BackupResponse::from_backup(&backup)),
    ))
}

/// Delete a backup (row + file). Admin only. Idempotent.
#[utoipa::path(
    delete,
    path = "/api/v1/backups/{id}",
    tag = "backups",
    params(
        ("id" = String, Path, description = "Backup ID"),
    ),
    responses(
        (status = 204, description = "Backup deleted"),
        (status = 404, description = "Backup not found", body = ErrorBody),
        (status = 422, description = "Invalid id", body = ErrorBody),
        (status = 401, description = "Authentication required"),
        (status = 403, description = "Admin only"),
    )
)]
async fn delete_backup(
    State(service): State<BackupService>,
    auth: AuthUser,
    AxumPath(id): AxumPath<String>,
) -> Result<StatusCode, ApiError> {
    require_admin(&auth)?;
    service.delete(BackupId::parse_str(&id)?).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Download a backup file (attachment, Range support). Admin only.
#[utoipa::path(
    get,
    path = "/api/v1/backups/{id}",
    tag = "backups",
    params(
        ("id" = String, Path, description = "Backup ID"),
    ),
    responses(
        (status = 200, description = "Backup file (application/octet-stream)"),
        (status = 404, description = "Backup not found", body = ErrorBody),
        (status = 422, description = "Invalid id", body = ErrorBody),
        (status = 401, description = "Authentication required"),
        (status = 403, description = "Admin only"),
    )
)]
async fn download_backup(
    State(service): State<BackupService>,
    auth: AuthUser,
    AxumPath(id): AxumPath<String>,
    headers: HeaderMap,
) -> Result<axum::response::Response, ApiError> {
    require_admin(&auth)?;
    let path = service.file_path(BackupId::parse_str(&id)?).await?;
    let size = tokio::fs::metadata(&path)
        .await
        .map_err(|_| BackupError::RestoreFailed("backup file missing on disk".into()))?
        .len() as i64;
    let filename = file_name_of(&path);
    serve_file(&path, &filename, size, "application/octet-stream", &headers).await
}

/// Request a restore — full-DB rollback applied at next boot. Admin only.
#[utoipa::path(
    post,
    path = "/api/v1/backups/{id}/restore",
    tag = "backups",
    params(
        ("id" = String, Path, description = "Backup ID"),
    ),
    responses(
        (status = 202, description = "Restore accepted — applies on next restart", body = RestoreAcceptedResponse),
        (status = 404, description = "Backup not found", body = ErrorBody),
        (status = 422, description = "Invalid id", body = ErrorBody),
        (status = 401, description = "Authentication required"),
        (status = 403, description = "Admin only"),
    )
)]
async fn restore_backup(
    State(service): State<BackupService>,
    auth: AuthUser,
    AxumPath(id): AxumPath<String>,
) -> Result<(StatusCode, Json<RestoreAcceptedResponse>), ApiError> {
    require_admin(&auth)?;
    let accepted = service.restore(BackupId::parse_str(&id)?).await?;
    Ok((
        StatusCode::ACCEPTED,
        Json(RestoreAcceptedResponse {
            restart_required: accepted.restart_required,
            message: "Restore will be applied on the next restart — it replaces ALL server data (users, settings overrides, schedules) with the backup point.".to_owned(),
        }),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use http_body_util::BodyExt;
    use mariner_core::services::BackupService;
    use mariner_core::test_support::{seed_user, test_db};
    use tower::util::ServiceExt;

    async fn body_json(response: axum::response::Response) -> serde_json::Value {
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        serde_json::from_slice(&bytes).unwrap()
    }

    async fn state_with_backups() -> (
        crate::AppState,
        String,
        mariner_core::test_support::TestDb,
        std::path::PathBuf,
    ) {
        let db = test_db().await;
        let dir = tempfile::tempdir().expect("tempdir");
        let backups_dir = dir.path().join("backups");
        let service = BackupService::new(
            db.pool.clone(),
            db.db_path(),
            backups_dir.clone(),
            "Mariner".to_owned(),
        )
        .with_write_actor(db.handle.clone());
        let mut state =
            crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
        state = state.with_backup_service(service);
        let admin = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .unwrap();
        let token = state.auth_service.create_session(admin.id).await.unwrap();
        (state, token, db, backups_dir)
    }

    #[tokio::test]
    async fn backups_require_admin() {
        let db = test_db().await;
        let dir = tempfile::tempdir().expect("tempdir");
        let service = BackupService::new(
            db.pool.clone(),
            db.db_path(),
            dir.path().join("backups"),
            "Mariner".to_owned(),
        )
        .with_write_actor(db.handle.clone());
        let mut state =
            crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
        state = state.with_backup_service(service);
        let standard = seed_user(&db.handle, "standard", false).await;
        let token = state
            .auth_service
            .create_session(standard.id)
            .await
            .unwrap();
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/backups")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn create_list_delete_restore_download_cycle() {
        let (state, token, _db, backups_dir) = state_with_backups().await;
        let app = router().with_state(state);

        // Create → 201 + row. The body is captured first so a failure reports
        // the server's error JSON instead of a bare status-code mismatch.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/backups")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = res.status();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(
            status,
            StatusCode::CREATED,
            "create body: {}",
            String::from_utf8_lossy(&bytes)
        );
        let created: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let id = created["id"].as_str().unwrap().to_owned();
        assert!(created["size_bytes"].as_i64().unwrap() > 0);
        assert!(!backups_dir.join("restore.pending").exists());
        assert!(backups_dir
            .read_dir()
            .expect("read backups dir")
            .filter_map(|e| e.ok())
            .any(|e| e.file_name().to_string_lossy().ends_with(".db")));

        // List → 1 entry.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/backups")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let list = body_json(res).await;
        assert_eq!(list.as_array().unwrap().len(), 1);
        assert_eq!(list[0]["id"], id);

        // Download → 200 attachment.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/backups/{id}"))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert!(res
            .headers()
            .get("content-disposition")
            .unwrap()
            .to_str()
            .unwrap()
            .contains("attachment"));

        // Restore → 202 + restart banner.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1/backups/{id}/restore"))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::ACCEPTED);
        let restore = body_json(res).await;
        assert_eq!(restore["restart_required"], true);
        assert!(
            backups_dir.join("restore.pending").is_file(),
            "marker written"
        );

        // Delete → 204; missing → 404.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri(format!("/api/v1/backups/{id}"))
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
                    .uri(format!("/api/v1/backups/{id}"))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
    }
}
