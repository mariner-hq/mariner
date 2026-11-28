//! On-demand job (queue) model.
//!
//! Execution state lives here; a domain row (e.g. a download artifact) holds a
//! nullable `job_id` reference. The queue never stores domain payloads beyond
//! the opaque `config` JSON, which the handler validates.

use crate::{JobId, JobRunId, JobStatus, ProgressUnit, UserId, WaitingReason};

/// One on-demand job row.
#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
pub struct Job {
    pub id: JobId,
    /// Stable catalog token (`download_transcode`, …). Never rendered to users
    /// through the public event stream.
    pub kind: String,
    /// Optional scope ref (e.g. a media item id) for admin grouping.
    pub subject: Option<String>,
    /// Opaque JSON payload, validated by the handler at the trust boundary.
    pub config: String,
    pub status: JobStatus,
    pub priority: i64,
    /// Earliest instant the dispatcher may claim this job.
    pub available_at: i64,
    /// Runs that produced a verdict (success, error, timeout, panic, cancel).
    pub attempts: i64,
    pub max_attempts: i64,
    /// Claims lost to process death — never consumes `max_attempts`.
    pub interruptions: i64,
    pub max_interruptions: i64,
    /// Coalescing key, unique across active rows only.
    pub dedupe_key: Option<String>,
    pub owner_user_id: Option<UserId>,
    pub progress_done: Option<i64>,
    pub progress_total: Option<i64>,
    pub progress_unit: Option<ProgressUnit>,
    /// Units per second (e.g. ffmpeg `speed` × duration units) — the UI derives
    /// its ETA from this, so no server-side user-facing string is ever stored.
    pub progress_rate: Option<f64>,
    /// Set while a `queued` job is deliberately parked (e.g. live playback).
    pub waiting_reason: Option<WaitingReason>,
    pub error: Option<String>,
    pub cancel_requested: bool,
    pub created_at: i64,
    pub started_at: Option<i64>,
    pub finished_at: Option<i64>,
    pub updated_at: i64,
}

impl Job {
    /// Whether the job is in an active (claimable or running) state.
    pub fn is_active(&self) -> bool {
        self.status.is_active()
    }

    /// The attempt number a run row should carry for the current claim.
    pub fn current_attempt(&self) -> i64 {
        self.attempts.max(1)
    }
}

/// A job joined with its owning user's name — the admin list row.
///
/// A projection, not a second `Job`: the list never needs `config`, the dedupe
/// key or the cancel flag, and keeping them out avoids shipping a payload the
/// admin table would only discard.
#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
pub struct JobListRow {
    pub id: JobId,
    pub kind: String,
    pub subject: Option<String>,
    /// Display title when the subject is a media item (admin list join).
    pub subject_title: Option<String>,
    pub status: JobStatus,
    pub priority: i64,
    pub attempts: i64,
    pub max_attempts: i64,
    pub interruptions: i64,
    pub max_interruptions: i64,
    pub owner_user_id: Option<UserId>,
    /// Owning account name (`None` for system jobs or a deleted account).
    pub owner_username: Option<String>,
    pub progress_done: Option<i64>,
    pub progress_total: Option<i64>,
    pub progress_unit: Option<ProgressUnit>,
    pub progress_rate: Option<f64>,
    pub waiting_reason: Option<WaitingReason>,
    pub error: Option<String>,
    pub created_at: i64,
    pub started_at: Option<i64>,
    pub finished_at: Option<i64>,
}

/// Fields for the first insert of a job. Every lifecycle column starts at its
/// schema default so an insert can never mint a job in a non-`queued` state.
#[derive(Debug, Clone)]
pub struct NewJob {
    pub id: JobId,
    pub kind: String,
    pub subject: Option<String>,
    pub config: String,
    pub priority: i64,
    pub available_at: i64,
    pub max_attempts: i64,
    pub max_interruptions: i64,
    pub dedupe_key: Option<String>,
    pub owner_user_id: Option<UserId>,
    pub created_at: i64,
}

/// A progress snapshot written by a running handler.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct JobProgress {
    pub done: i64,
    pub total: Option<i64>,
    pub unit: ProgressUnit,
    pub rate: Option<f64>,
}

/// Queue depth snapshot used to initialise the dispatcher's in-memory signal at
/// boot (one query, then zero DB traffic while idle).
#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::FromRow)]
pub struct QueuedStats {
    pub queued: i64,
    pub min_available_at: Option<i64>,
}

/// Admin list filters. `limit <= 0` means "use the default page size".
#[derive(Debug, Clone, Default)]
pub struct JobFilter {
    pub status: Option<JobStatus>,
    pub kind: Option<String>,
    pub owner_user_id: Option<UserId>,
    pub limit: i64,
    pub offset: i64,
}

/// One dispatched attempt of a job — the "Attempt N of M" history.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct JobRun {
    pub id: JobRunId,
    pub job_id: JobId,
    pub attempt: i64,
    pub started_at: i64,
    pub finished_at: Option<i64>,
    /// Diagnostic vocabulary: `succeeded|failed|cancelled|interrupted`.
    /// Deliberately independent of [`JobStatus`].
    pub status: String,
    pub error: Option<String>,
    pub summary: Option<String>,
}

/// Fields for appending one run-history row.
#[derive(Debug, Clone)]
pub struct NewJobRun {
    pub id: JobRunId,
    pub job_id: JobId,
    pub attempt: i64,
    pub started_at: i64,
    pub finished_at: Option<i64>,
    pub status: String,
    pub error: Option<String>,
    pub summary: Option<String>,
}
