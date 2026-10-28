//! Admin endpoints for the on-demand job queue.
//!
//! Read + operate only: the queue is fed by feature services (downloads, …),
//! never by a client. Every route is admin-only.

use crate::error::{ApiError, ErrorBody};
use crate::middleware::{require_admin, AuthUser};
use crate::routes::dto::{JobListResponse, JobResponse, JobRunResponse};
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

fn to_response(service: &QueueService, job: &mariner_core::Job) -> JobResponse {
    let label = service.label_for(&job.kind).unwrap_or(&job.kind);
    JobResponse::from_job(job, label)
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
        ("limit" = Option<i64>, Query, description = "Page size (default 50, max 200)"),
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
    let filter = JobFilter {
        status,
        kind: query.kind,
        owner_user_id,
        limit: query.limit.unwrap_or(50),
        offset: query.offset.unwrap_or(0),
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
    let job = service.get(&JobId::parse_str(&id)?).await?;
    Ok(Json(to_response(&service, &job)))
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
    // Existence check so a missing job is a 404 rather than an empty list.
    service.get(&job_id).await?;
    let runs = service.runs(&job_id, query.limit.unwrap_or(20)).await?;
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
    let job = service.cancel(&JobId::parse_str(&id)?).await?;
    Ok(Json(to_response(&service, &job)))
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
    let job = service.retry(&JobId::parse_str(&id)?).await?;
    Ok(Json(to_response(&service, &job)))
}
