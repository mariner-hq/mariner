//! On-demand job (queue) DTOs.
//!
//! Execution state is exposed for the admin queue panel: what is running, how
//! far along it is, why it is waiting, and the attempt history. Progress is
//! numeric so the client owns every user-facing string.

use mariner_core::{Job, JobListRow, JobRun};
use serde::Serialize;
use utoipa::ToSchema;

/// Whole-percent completion, when a total is known.
fn percent(done: i64, total: Option<i64>) -> Option<f64> {
    match total {
        Some(total) if total > 0 => Some((done as f64 / total as f64 * 100.0).clamp(0.0, 100.0)),
        _ => None,
    }
}

/// The progress cursor of a running job.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct JobProgressResponse {
    pub done: i64,
    pub total: Option<i64>,
    /// `us` | `bytes` | `items` | `percent`.
    pub unit: String,
    pub percent: Option<f64>,
    /// Throughput in `unit` units per second, when the handler reports it.
    pub rate: Option<f64>,
}

/// One on-demand job.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct JobResponse {
    pub id: String,
    /// Stable catalog token (`download_transcode`, …).
    pub kind: String,
    /// Human label from the job catalog (falls back to `kind`).
    pub label: String,
    pub subject: Option<String>,
    /// `queued` | `running` | `succeeded` | `failed` | `cancelled`.
    pub status: String,
    pub priority: i64,
    /// Runs that produced a verdict.
    pub attempts: i64,
    pub max_attempts: i64,
    /// Claims lost to process death (never consumes `max_attempts`).
    pub interruptions: i64,
    pub max_interruptions: i64,
    pub owner_user_id: Option<String>,
    /// Owning account name (`None` for system jobs or a deleted account).
    pub owner_username: Option<String>,
    pub progress: Option<JobProgressResponse>,
    /// `playback_active` when parked by the politeness gate.
    pub waiting_reason: Option<String>,
    pub error: Option<String>,
    pub created_at: i64,
    pub started_at: Option<i64>,
    pub finished_at: Option<i64>,
}

impl JobResponse {
    /// Build a DTO from a domain row plus its catalog label.
    pub fn from_job(job: &Job, label: &str) -> Self {
        let progress = job.progress_done.and_then(|done| {
            job.progress_unit.as_ref().map(|unit| JobProgressResponse {
                done,
                total: job.progress_total,
                unit: unit.as_str().to_owned(),
                percent: percent(done, job.progress_total),
                rate: job.progress_rate,
            })
        });
        Self {
            id: job.id.to_string(),
            kind: job.kind.clone(),
            label: label.to_owned(),
            subject: job.subject.clone(),
            status: job.status.as_str().to_owned(),
            priority: job.priority,
            attempts: job.attempts,
            max_attempts: job.max_attempts,
            interruptions: job.interruptions,
            max_interruptions: job.max_interruptions,
            owner_user_id: job.owner_user_id.as_ref().map(ToString::to_string),
            owner_username: None,
            progress,
            waiting_reason: job.waiting_reason.map(|reason| reason.as_str().to_owned()),
            error: job.error.clone(),
            created_at: job.created_at,
            started_at: job.started_at,
            finished_at: job.finished_at,
        }
    }
}

impl JobResponse {
    /// Build a DTO from an admin list row (includes the owner's name).
    pub fn from_list_row(row: &JobListRow, label: &str) -> Self {
        let progress = row.progress_done.and_then(|done| {
            row.progress_unit.as_ref().map(|unit| JobProgressResponse {
                done,
                total: row.progress_total,
                unit: unit.as_str().to_owned(),
                percent: percent(done, row.progress_total),
                rate: row.progress_rate,
            })
        });
        Self {
            id: row.id.to_string(),
            kind: row.kind.clone(),
            label: label.to_owned(),
            subject: row.subject.clone(),
            status: row.status.as_str().to_owned(),
            priority: row.priority,
            attempts: row.attempts,
            max_attempts: row.max_attempts,
            interruptions: row.interruptions,
            max_interruptions: row.max_interruptions,
            owner_user_id: row.owner_user_id.as_ref().map(ToString::to_string),
            owner_username: row.owner_username.clone(),
            progress,
            waiting_reason: row.waiting_reason.map(|reason| reason.as_str().to_owned()),
            error: row.error.clone(),
            created_at: row.created_at,
            started_at: row.started_at,
            finished_at: row.finished_at,
        }
    }
}

/// A page of jobs plus the total matching count.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct JobListResponse {
    pub jobs: Vec<JobResponse>,
    pub total: i64,
}

impl JobListResponse {
    pub fn new(jobs: Vec<JobResponse>, total: i64) -> Self {
        Self { jobs, total }
    }
}

/// One attempt of a job — the runs drawer.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct JobRunResponse {
    pub id: String,
    pub attempt: i64,
    pub started_at: i64,
    pub finished_at: Option<i64>,
    /// `succeeded` | `failed` | `cancelled` | `interrupted`.
    pub status: String,
    pub error: Option<String>,
    pub summary: Option<String>,
}

impl JobRunResponse {
    pub fn from_run(run: &JobRun) -> Self {
        Self {
            id: run.id.to_string(),
            attempt: run.attempt,
            started_at: run.started_at,
            finished_at: run.finished_at,
            status: run.status.clone(),
            error: run.error.clone(),
            summary: run.summary.clone(),
        }
    }
}
