//! Admin scheduled-task management.
//!
//! The generic scheduler engine's CRUD surface: list tasks, edit their
//! schedule/enabled flag, run one now, delete one, and discover the registered
//! kinds. Admin-only.

use crate::error::ApiError;
use crate::error::ErrorBody;
use crate::middleware::{AuthUser, require_admin};
use crate::routes::dto;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, patch, post};
use axum::{Json, Router};
use mariner_core::ScheduledTaskId;
use mariner_core::services::SchedulerService;

/// Routes for `/api/v1/admin/scheduled-tasks` and `/api/v1/admin/job-kinds`.
pub fn router() -> Router<crate::AppState> {
    Router::new()
        .route(
            "/api/v1/admin/scheduled-tasks",
            get(list_tasks).post(create_task),
        )
        .route(
            "/api/v1/admin/scheduled-tasks/:id",
            patch(update_task).delete(delete_task),
        )
        .route("/api/v1/admin/scheduled-tasks/:id/runs", get(list_runs))
        .route("/api/v1/admin/scheduled-tasks/:id/run", post(run_task))
        .route("/api/v1/admin/job-kinds", get(list_job_kinds))
}

/// Every scheduled task.
#[utoipa::path(
    get,
    path = "/api/v1/admin/scheduled-tasks",
    responses(
        (status = 200, description = "All scheduled tasks", body = Vec<dto::ScheduledTaskResponse>),
        (status = 401, description = "Authentication required"),
        (status = 403, description = "Admin only"),
    ),
    tag = "scheduled-tasks"
)]
async fn list_tasks(
    State(service): State<SchedulerService>,
    auth: AuthUser,
) -> Result<Json<Vec<dto::ScheduledTaskResponse>>, ApiError> {
    require_admin(&auth)?;
    let tasks = service.list().await?;
    Ok(Json(
        tasks
            .iter()
            .map(dto::ScheduledTaskResponse::from_task)
            .collect(),
    ))
}

/// The registered task kinds (for the create/edit dropdown).
#[utoipa::path(
    get,
    path = "/api/v1/admin/job-kinds",
    responses(
        (status = 200, description = "Registered task kinds", body = Vec<dto::JobKindResponse>),
        (status = 401, description = "Authentication required"),
        (status = 403, description = "Admin only"),
    ),
    tag = "scheduled-tasks"
)]
async fn list_job_kinds(
    State(service): State<SchedulerService>,
    auth: AuthUser,
) -> Result<Json<Vec<dto::JobKindResponse>>, ApiError> {
    require_admin(&auth)?;
    Ok(Json(
        service
            .job_kinds()
            .iter()
            .map(dto::JobKindResponse::from_info)
            .collect(),
    ))
}

/// Create a scheduled task.
#[utoipa::path(
    post,
    path = "/api/v1/admin/scheduled-tasks",
    request_body = dto::CreateScheduledTaskRequest,
    responses(
        (status = 201, description = "Task created", body = dto::ScheduledTaskResponse),
        (status = 401, description = "Authentication required"),
        (status = 403, description = "Admin only"),
        (status = 422, description = "Unknown kind, missing subject, or duplicate", body = ErrorBody),
    ),
    tag = "scheduled-tasks"
)]
async fn create_task(
    State(service): State<SchedulerService>,
    auth: AuthUser,
    Json(req): Json<dto::CreateScheduledTaskRequest>,
) -> Result<(StatusCode, Json<dto::ScheduledTaskResponse>), ApiError> {
    require_admin(&auth)?;
    let spec = mariner_core::ScheduleSpec::from(req.schedule);
    let task = service
        .create(&req.kind, req.subject, &spec, req.enabled)
        .await?;
    Ok((
        StatusCode::CREATED,
        Json(dto::ScheduledTaskResponse::from_task(&task)),
    ))
}

/// Edit a scheduled task's schedule and enabled flag.
#[utoipa::path(
    patch,
    path = "/api/v1/admin/scheduled-tasks/{id}",
    request_body = dto::UpdateScheduledTaskRequest,
    responses(
        (status = 204, description = "Task updated"),
        (status = 401, description = "Authentication required"),
        (status = 403, description = "Admin only"),
        (status = 404, description = "Task not found", body = ErrorBody),
    ),
    tag = "scheduled-tasks"
)]
async fn update_task(
    State(service): State<SchedulerService>,
    auth: AuthUser,
    Path(id): Path<String>,
    Json(req): Json<dto::UpdateScheduledTaskRequest>,
) -> Result<StatusCode, ApiError> {
    require_admin(&auth)?;
    let id = ScheduledTaskId::parse_str(&id)?;
    let spec = mariner_core::ScheduleSpec::from(req.schedule);
    service.update(&id, &spec, req.enabled).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Delete a scheduled task.
#[utoipa::path(
    delete,
    path = "/api/v1/admin/scheduled-tasks/{id}",
    responses(
        (status = 204, description = "Task deleted"),
        (status = 401, description = "Authentication required"),
        (status = 403, description = "Admin only"),
        (status = 422, description = "Invalid id", body = ErrorBody),
    ),
    tag = "scheduled-tasks"
)]
async fn delete_task(
    State(service): State<SchedulerService>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    require_admin(&auth)?;
    let id = ScheduledTaskId::parse_str(&id)?;
    service.delete(&id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Run a scheduled task immediately.
#[utoipa::path(
    post,
    path = "/api/v1/admin/scheduled-tasks/{id}/run",
    responses(
        (status = 204, description = "Task triggered"),
        (status = 401, description = "Authentication required"),
        (status = 403, description = "Admin only"),
        (status = 422, description = "Invalid id", body = ErrorBody),
    ),
    tag = "scheduled-tasks"
)]
async fn run_task(
    State(service): State<SchedulerService>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    require_admin(&auth)?;
    let id = ScheduledTaskId::parse_str(&id)?;
    service.run_now(&id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The most recent runs of a task.
#[utoipa::path(
    get,
    path = "/api/v1/admin/scheduled-tasks/{id}/runs",
    responses(
        (status = 200, description = "Recent runs", body = Vec<dto::ScheduledTaskRunResponse>),
        (status = 401, description = "Authentication required"),
        (status = 403, description = "Admin only"),
        (status = 422, description = "Invalid id", body = ErrorBody),
    ),
    tag = "scheduled-tasks"
)]
async fn list_runs(
    State(service): State<SchedulerService>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<Json<Vec<dto::ScheduledTaskRunResponse>>, ApiError> {
    require_admin(&auth)?;
    let id = ScheduledTaskId::parse_str(&id)?;
    let runs = service.recent_runs(&id, 50).await?;
    Ok(Json(
        runs.iter()
            .map(dto::ScheduledTaskRunResponse::from_run)
            .collect(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_helpers::{authenticated_test_state, body_json};
    use axum::body::Body;
    use axum::http::Request;
    use mariner_core::events::EventBus;
    use mariner_core::scanner::{ScanOrchestratorService, ScannerService};
    use mariner_core::services::{ExecutorRegistry, ScanLibraryExecutor, SchedulerService};
    use mariner_core::test_support::{TestDb, seed_user};
    use tower::util::ServiceExt;

    /// The `TestDb` must stay alive for the whole test — dropping it deletes the
    /// temp database the pool then reopens empty.
    async fn test_app() -> (axum::Router, String, TestDb) {
        let (state, token, db) = authenticated_test_state().await;
        let events = EventBus::new();
        let orch = ScanOrchestratorService::new(
            db.pool.clone(),
            ScannerService::with_event_bus(db.pool.clone(), events.clone()),
            events,
            Some(db.handle.clone()),
        );
        let mut registry = ExecutorRegistry::new();
        registry.register(std::sync::Arc::new(ScanLibraryExecutor::new(orch)));
        let scheduler =
            SchedulerService::new(db.pool.clone(), registry).with_write_actor(db.handle.clone());
        let state = state.with_scheduler_service(scheduler);
        (router().with_state(state), token, db)
    }

    async fn call(
        app: &axum::Router,
        method: &str,
        uri: &str,
        token: &str,
        body: Option<serde_json::Value>,
    ) -> (StatusCode, serde_json::Value) {
        let mut req = Request::builder()
            .method(method)
            .uri(uri)
            .header("cookie", format!("mariner_session={token}"));
        let body = match body {
            Some(value) => {
                req = req.header("content-type", "application/json");
                Body::from(value.to_string())
            }
            None => Body::empty(),
        };
        let res = app.clone().oneshot(req.body(body).unwrap()).await.unwrap();
        let status = res.status();
        if status == StatusCode::NO_CONTENT {
            return (status, serde_json::Value::Null);
        }
        (status, body_json(res).await)
    }

    #[tokio::test]
    async fn scheduled_task_crud_round_trip_is_admin_only() {
        let (app, token, _db) = test_app().await;

        let (status, kinds) = call(&app, "GET", "/api/v1/admin/job-kinds", &token, None).await;
        assert_eq!(status, StatusCode::OK);
        assert!(
            kinds
                .as_array()
                .unwrap()
                .iter()
                .any(|k| k["kind"] == "scan")
        );

        let (status, created) = call(
            &app,
            "POST",
            "/api/v1/admin/scheduled-tasks",
            &token,
            Some(serde_json::json!({
                "kind": "scan",
                "subject": "00000000-0000-4000-8000-000000000001",
                "schedule": {"kind": "interval", "seconds": 3600},
            })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "body: {created:?}");
        let task_id = created["id"].as_str().unwrap().to_owned();

        let (status, _) = call(
            &app,
            "POST",
            "/api/v1/admin/scheduled-tasks",
            &token,
            Some(serde_json::json!({
                "kind": "scan",
                "subject": "00000000-0000-4000-8000-000000000001",
                "schedule": {"kind": "interval", "seconds": 3600},
            })),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

        let (status, list) = call(&app, "GET", "/api/v1/admin/scheduled-tasks", &token, None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(list.as_array().unwrap().len(), 1);

        let (status, _) = call(
            &app,
            "PATCH",
            &format!("/api/v1/admin/scheduled-tasks/{task_id}"),
            &token,
            Some(serde_json::json!({
                "schedule": {"kind": "daily", "hour": 3, "minute": 30},
                "enabled": false,
            })),
        )
        .await;
        assert_eq!(status, StatusCode::NO_CONTENT);

        let (status, runs) = call(
            &app,
            "GET",
            &format!("/api/v1/admin/scheduled-tasks/{task_id}/runs"),
            &token,
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(runs.as_array().unwrap().is_empty());

        let (status, _) = call(
            &app,
            "DELETE",
            &format!("/api/v1/admin/scheduled-tasks/{task_id}"),
            &token,
            None,
        )
        .await;
        assert_eq!(status, StatusCode::NO_CONTENT);
    }

    #[tokio::test]
    async fn standard_user_cannot_list_scheduled_tasks() {
        let (state, _token, db) = authenticated_test_state().await;
        let standard = seed_user(&db.handle, "standard", false).await;
        let std_token = state
            .auth_service
            .create_session(standard.id)
            .await
            .unwrap();
        let app = router().with_state(state);

        let (status, _) = call(
            &app,
            "GET",
            "/api/v1/admin/scheduled-tasks",
            &std_token,
            None,
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn scan_kind_requires_a_subject() {
        let (app, token, _db) = test_app().await;
        let (status, _) = call(
            &app,
            "POST",
            "/api/v1/admin/scheduled-tasks",
            &token,
            Some(serde_json::json!({
                "kind": "scan",
                "schedule": {"kind": "interval", "seconds": 3600},
            })),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    }
}
