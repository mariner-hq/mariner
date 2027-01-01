//! Admin endpoints for the on-demand job queue. Read + operate only: the queue is
//! fed by feature services, never by a client, and every route is admin-only.

use crate::error::{ApiError, ErrorBody};
use crate::middleware::{AuthUser, require_admin};
use crate::routes::dto::{JobListResponse, JobResponse, JobRunResponse, JobSummaryResponse};
use axum::extract::{Path, Query, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use mariner_core::services::QueueService;
use mariner_core::{JobFilter, JobId, JobStatus, UserId};
use serde::Deserialize;
use utoipa::ToSchema;

pub fn router() -> Router<crate::AppState> {
    Router::new()
        .route("/api/v1/admin/jobs", get(list_jobs))
        .route("/api/v1/admin/jobs/summary", get(queue_summary))
        .route("/api/v1/admin/jobs/:id", get(get_job))
        .route("/api/v1/admin/jobs/:id/runs", get(list_job_runs))
        .route("/api/v1/admin/jobs/:id/cancel", post(cancel_job))
        .route("/api/v1/admin/jobs/:id/retry", post(retry_job))
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct ListJobsQuery {
    status: Option<String>,
    kind: Option<String>,
    owner_user_id: Option<String>,
    limit: Option<i64>,
    offset: Option<i64>,
}

#[derive(Debug, Deserialize)]
struct ListRunsQuery {
    limit: Option<i64>,
}

/// List jobs newest-first, optionally filtered.
#[utoipa::path(
    get,
    path = "/api/v1/admin/jobs",
    tag = "jobs",
    params(
        ("status" = Option<String>, Query, description = "queued | running | succeeded | failed | cancelled"),
        ("kind" = Option<String>, Query, description = "Catalog kind, e.g. download_transcode"),
        ("owner_user_id" = Option<String>, Query, description = "Owning user id"),
        ("limit" = Option<i64>, Query, description = "Page size (default 20, max 100)"),
        ("offset" = Option<i64>, Query, description = "Page offset"),
    ),
    responses(
        (status = 200, description = "Jobs page", body = JobListResponse),
        (status = 403, description = "Admin only", body = ErrorBody),
        (status = 422, description = "Invalid status or owner id", body = ErrorBody),
    )
)]
async fn list_jobs(
    State(service): State<QueueService>,
    auth: AuthUser,
    Query(query): Query<ListJobsQuery>,
) -> Result<Json<JobListResponse>, ApiError> {
    require_admin(&auth)?;
    let status =
        match query.status.as_deref() {
            Some(raw) => Some(JobStatus::parse(raw).ok_or_else(|| {
                ApiError::UnprocessableEntity(format!("unknown job status: {raw}"))
            })?),
            None => None,
        };
    let owner_user_id = query
        .owner_user_id
        .as_deref()
        .map(UserId::parse_str)
        .transpose()?;
    if query.kind.as_ref().is_some_and(|kind| kind.len() > 64) {
        return Err(ApiError::UnprocessableEntity(
            "kind must be at most 64 characters".to_owned(),
        ));
    }
    let (offset, limit) =
        crate::routes::pagination::clamp_pagination(crate::routes::pagination::PaginationParams {
            offset: query.offset,
            limit: query.limit,
        });
    let filter = JobFilter {
        status,
        kind: query.kind,
        owner_user_id,
        limit,
        offset,
    };
    let (jobs, total) = service.list(filter).await?;
    Ok(Json(JobListResponse::new(
        jobs.iter()
            .map(|row| {
                let label = service.label_for(&row.kind).unwrap_or(&row.kind);
                JobResponse::from_list_row(row, label)
            })
            .collect(),
        total,
    )))
}

/// Aggregate counts for the queue header.
#[utoipa::path(
    get,
    path = "/api/v1/admin/jobs/summary",
    tag = "jobs",
    responses(
        (status = 200, description = "Queue counts by status", body = JobSummaryResponse),
        (status = 403, description = "Admin only", body = ErrorBody),
    )
)]
async fn queue_summary(
    State(service): State<QueueService>,
    auth: AuthUser,
) -> Result<Json<JobSummaryResponse>, ApiError> {
    require_admin(&auth)?;
    let summary = service.summary().await?;
    Ok(Json(JobSummaryResponse::from_summary(&summary, |kind| {
        service.label_for(kind)
    })))
}

/// One job.
#[utoipa::path(
    get,
    path = "/api/v1/admin/jobs/{id}",
    tag = "jobs",
    params(("id" = String, Path, description = "Job id")),
    responses(
        (status = 200, description = "Job", body = JobResponse),
        (status = 404, description = "Job not found", body = ErrorBody),
        (status = 403, description = "Admin only", body = ErrorBody),
    )
)]
async fn get_job(
    State(service): State<QueueService>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<Json<JobResponse>, ApiError> {
    require_admin(&auth)?;
    let job = service.get_with_owner(&JobId::parse_str(&id)?).await?;
    let label = service.label_for(&job.kind).unwrap_or(&job.kind);
    Ok(Json(JobResponse::from_list_row(&job, label)))
}

/// Attempt history for one job, newest first.
#[utoipa::path(
    get,
    path = "/api/v1/admin/jobs/{id}/runs",
    tag = "jobs",
    params(
        ("id" = String, Path, description = "Job id"),
        ("limit" = Option<i64>, Query, description = "Max rows (default 20)"),
    ),
    responses(
        (status = 200, description = "Attempt history", body = Vec<JobRunResponse>),
        (status = 404, description = "Job not found", body = ErrorBody),
        (status = 403, description = "Admin only", body = ErrorBody),
    )
)]
async fn list_job_runs(
    State(service): State<QueueService>,
    auth: AuthUser,
    Path(id): Path<String>,
    Query(query): Query<ListRunsQuery>,
) -> Result<Json<Vec<JobRunResponse>>, ApiError> {
    require_admin(&auth)?;
    let job_id = JobId::parse_str(&id)?;
    // Cheap existence probe so a missing job is a 404, not an empty list.
    service.get(&job_id).await?;
    let (_, limit) =
        crate::routes::pagination::clamp_pagination(crate::routes::pagination::PaginationParams {
            offset: None,
            limit: query.limit,
        });
    let runs = service.runs(&job_id, limit).await?;
    Ok(Json(runs.iter().map(JobRunResponse::from_run).collect()))
}

/// Request cancellation. Queued jobs stop immediately; running jobs are asked
/// to stop and the handler records the verdict.
#[utoipa::path(
    post,
    path = "/api/v1/admin/jobs/{id}/cancel",
    tag = "jobs",
    params(("id" = String, Path, description = "Job id")),
    responses(
        (status = 200, description = "Current job state", body = JobResponse),
        (status = 404, description = "Job not found", body = ErrorBody),
        (status = 403, description = "Admin only", body = ErrorBody),
    )
)]
async fn cancel_job(
    State(service): State<QueueService>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<Json<JobResponse>, ApiError> {
    require_admin(&auth)?;
    let job_id = JobId::parse_str(&id)?;
    service
        .cancel(&job_id, Some(&auth.user.id), auth.is_admin())
        .await?;
    let job = service.get_with_owner(&job_id).await?;
    let label = service.label_for(&job.kind).unwrap_or(&job.kind);
    Ok(Json(JobResponse::from_list_row(&job, label)))
}

/// Retry a failed or cancelled job in place (fresh budgets, history kept).
#[utoipa::path(
    post,
    path = "/api/v1/admin/jobs/{id}/retry",
    tag = "jobs",
    params(("id" = String, Path, description = "Job id")),
    responses(
        (status = 200, description = "Current job state", body = JobResponse),
        (status = 404, description = "Job not found", body = ErrorBody),
        (status = 409, description = "Job is not retryable in its current state", body = ErrorBody),
        (status = 403, description = "Admin only", body = ErrorBody),
    )
)]
async fn retry_job(
    State(service): State<QueueService>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<Json<JobResponse>, ApiError> {
    require_admin(&auth)?;
    let job_id = JobId::parse_str(&id)?;
    service
        .retry(&job_id, Some(&auth.user.id), auth.is_admin())
        .await?;
    let job = service.get_with_owner(&job_id).await?;
    let label = service.label_for(&job.kind).unwrap_or(&job.kind);
    Ok(Json(JobResponse::from_list_row(&job, label)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_helpers::{authenticated_test_state, body_json};
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use mariner_core::services::{ExecutorRegistry, QueueService};
    use tower::util::ServiceExt;

    fn app_with(state: crate::AppState) -> axum::Router {
        router().with_state(state)
    }

    async fn get(app: axum::Router, uri: &str, token: &str) -> axum::response::Response {
        app.oneshot(
            Request::builder()
                .uri(uri)
                .header("cookie", format!("mariner_session={token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap()
    }

    #[tokio::test]
    async fn admin_can_list_an_empty_queue() {
        let (state, token, _db) = authenticated_test_state().await;
        let res = get(app_with(state), "/api/v1/admin/jobs", &token).await;
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["total"], 0);
        assert!(body["jobs"].as_array().expect("jobs array").is_empty());
    }

    #[tokio::test]
    async fn summary_counts_every_status_and_lists_the_kinds() {
        let (state, token, db) = authenticated_test_state().await;
        let state = state.with_queue_service(
            QueueService::new(db.pool.clone(), ExecutorRegistry::new())
                .with_write_actor(db.handle.clone()),
        );
        let now = mariner_core::test_support::now_secs();
        for _ in 0..2 {
            mariner_core::models::job::insert(
                &db.handle,
                &mariner_core::models::NewJob {
                    id: mariner_core::JobId::new(),
                    kind: "download_transcode".to_owned(),
                    subject: None,
                    config: "{}".to_owned(),
                    priority: 0,
                    available_at: now,
                    max_attempts: 0,
                    max_interruptions: 2,
                    dedupe_key: None,
                    owner_user_id: None,
                    created_at: now,
                },
            )
            .await
            .expect("insert job");
        }
        let body =
            body_json(get(app_with(state), "/api/v1/admin/jobs/summary", &token).await).await;
        assert_eq!(body["queued"], 2);
        assert_eq!(body["running"], 0);
        assert_eq!(body["total"], 2);
        assert_eq!(body["kinds"][0]["kind"], "download_transcode");
    }

    #[tokio::test]
    async fn listing_requires_admin() {
        let (state, _admin_token, db) = authenticated_test_state().await;
        let standard = mariner_core::test_support::seed_user(&db.handle, "standard", false).await;
        let token = state
            .auth_service
            .create_session(standard.id)
            .await
            .expect("session");
        let res = get(app_with(state), "/api/v1/admin/jobs", &token).await;
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn summary_requires_admin() {
        let (state, _admin_token, db) = authenticated_test_state().await;
        let standard =
            mariner_core::test_support::seed_user(&db.handle, "standard-summary", false).await;
        let token = state
            .auth_service
            .create_session(standard.id)
            .await
            .expect("session");
        let res = get(app_with(state), "/api/v1/admin/jobs/summary", &token).await;
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn unknown_status_is_unprocessable() {
        let (state, token, _db) = authenticated_test_state().await;
        for uri in [
            "/api/v1/admin/jobs?status=pending",
            "/api/v1/admin/jobs?status=",
        ] {
            let res = get(app_with(state.clone()), uri, &token).await;
            assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY, "{uri}");
        }
    }

    #[tokio::test]
    async fn status_filter_returns_matching_jobs_and_total() {
        let (state, token, db) = authenticated_test_state().await;
        let state = state.with_queue_service(
            QueueService::new(db.pool.clone(), ExecutorRegistry::new())
                .with_write_actor(db.handle.clone()),
        );
        let now = mariner_core::test_support::now_secs();
        let insert_job = |kind: &str| {
            let kind = kind.to_owned();
            let handle = db.handle.clone();
            async move {
                mariner_core::models::job::insert(
                    &handle,
                    &mariner_core::models::NewJob {
                        id: mariner_core::JobId::new(),
                        kind,
                        subject: None,
                        config: "{}".to_owned(),
                        priority: 0,
                        available_at: now,
                        max_attempts: 0,
                        max_interruptions: 2,
                        dedupe_key: None,
                        owner_user_id: None,
                        created_at: now,
                    },
                )
                .await
                .expect("insert job")
            }
        };
        let queued = insert_job("download_transcode").await;
        let cancelled = insert_job("download_transcode").await;
        assert!(
            mariner_core::models::job::cancel_queued(&db.handle, &cancelled.id, now)
                .await
                .expect("cancel job")
        );

        let res = get(
            app_with(state.clone()),
            "/api/v1/admin/jobs?status=queued",
            &token,
        )
        .await;
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["total"], 1);
        let jobs = body["jobs"].as_array().expect("jobs array");
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0]["id"], queued.id.to_string());
        assert_eq!(jobs[0]["status"], "queued");

        let res = get(
            app_with(state),
            "/api/v1/admin/jobs?status=cancelled",
            &token,
        )
        .await;
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["total"], 1);
        let jobs = body["jobs"].as_array().expect("jobs array");
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0]["id"], cancelled.id.to_string());
        assert_eq!(jobs[0]["status"], "cancelled");
    }

    #[tokio::test]
    async fn cancelling_or_reading_a_missing_job_is_404() {
        let (state, token, db) = authenticated_test_state().await;
        // A queue with a writer, so the 404 comes from the row lookup.
        let state = state.with_queue_service(
            QueueService::new(db.pool.clone(), ExecutorRegistry::new())
                .with_write_actor(db.handle.clone()),
        );
        let id = "00000000-0000-4000-8000-000000000000";
        for uri in [
            format!("/api/v1/admin/jobs/{id}"),
            format!("/api/v1/admin/jobs/{id}/runs"),
        ] {
            let res = get(app_with(state.clone()), &uri, &token).await;
            assert_eq!(res.status(), StatusCode::NOT_FOUND, "{uri}");
        }
        let res = app_with(state)
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1/admin/jobs/{id}/cancel"))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
    }
}
