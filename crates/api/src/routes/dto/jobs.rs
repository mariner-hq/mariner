//! On-demand job (queue) DTOs.
//!
//! Execution state is exposed for the admin queue panel: what is running, how
//! far along it is, why it is waiting, and the attempt history. Progress is
//! numeric so the client owns every user-facing string.

use mariner_core::{JobListRow, JobRun};
use serde::Serialize;
use utoipa::ToSchema;

/// The progress cursor of a running job.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct JobProgressResponse {
    pub done: i64,
    pub total: Option<i64>,
    /// `us` | `bytes` | `items` | `percent`.
    pub unit: String,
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
    /// Display title for an item subject (when it resolves), so the queue can
    /// show "Example Title" instead of an opaque UUID.
    pub subject_title: Option<String>,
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
    /// Build a DTO from an admin list row (owner name + subject title joined
    /// by the repository).
    pub fn from_list_row(row: &JobListRow, label: &str) -> Self {
        let progress = row.progress_done.and_then(|done| {
            row.progress_unit.as_ref().map(|unit| JobProgressResponse {
                done,
                total: row.progress_total,
                unit: unit.as_str().to_owned(),
                rate: row.progress_rate,
            })
        });
        Self {
            id: row.id.to_string(),
            kind: row.kind.clone(),
            label: label.to_owned(),
            subject: row.subject.clone(),
            subject_title: row.subject_title.clone(),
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

/// Aggregate queue state for the admin header.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct JobSummaryResponse {
    pub queued: i64,
    /// Queued jobs parked by the politeness gate.
    pub waiting: i64,
    pub running: i64,
    pub succeeded: i64,
    pub failed: i64,
    pub cancelled: i64,
    pub total: i64,
    /// Kinds present in the retained history (the kind filter's options).
    pub kinds: Vec<JobKindOptionResponse>,
}

/// One selectable kind in the queue's kind filter.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct JobKindOptionResponse {
    pub kind: String,
    pub label: String,
}

impl JobSummaryResponse {
    pub fn from_summary(
        summary: &mariner_core::services::QueueSummary,
        label_for: impl Fn(&str) -> Option<&'static str>,
    ) -> Self {
        Self {
            queued: summary.queued,
            waiting: summary.waiting,
            running: summary.running,
            succeeded: summary.succeeded,
            failed: summary.failed,
            cancelled: summary.cancelled,
            total: summary.total,
            kinds: summary
                .kinds
                .iter()
                .map(|kind| JobKindOptionResponse {
                    kind: kind.clone(),
                    label: label_for(kind).unwrap_or(kind.as_str()).to_owned(),
                })
                .collect(),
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
