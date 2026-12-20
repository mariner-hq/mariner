//! On-demand job repository — typed access to `jobs`/`job_runs`.
//!
//! Reads go through the pool; every write goes through the single-writer actor,
//! and each state transition is guarded on the expected current status so a
//! cancellation that lands mid-flight can never be overwritten.

use super::model::{
    Job, JobFilter, JobListRow, JobProgress, JobRun, NewJob, NewJobRun, QueuedStats,
    ScanProbeJobRef,
};
use crate::models::error::ModelError;
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WritePriority};
use crate::{JobId, JobRunId, JobStatus, ProgressUnit, UserId, WaitingReason};
use sqlx::{Sqlite, SqlitePool};

/// The full column list, spelled once; `sqlx::FromRow` maps by name.
const JOB_COLUMNS: &str = "id, kind, subject, config, status, priority, available_at, attempts, \
     max_attempts, interruptions, max_interruptions, dedupe_key, owner_user_id, progress_done, \
     progress_total, progress_unit, progress_rate, waiting_reason, error, cancel_requested, \
     created_at, started_at, finished_at, updated_at";

/// Claim a few candidates per pass: when a concurrent cancel wins the guarded
/// update for one, the loss becomes a retry instead of ending the whole drain.
const CLAIM_CANDIDATES: i64 = 4;

/// Default admin page size and its hard cap.
const DEFAULT_LIMIT: i64 = 50;
const MAX_LIMIT: i64 = 200;

fn text(value: impl ToString) -> SqlValue {
    SqlValue::text(value.to_string())
}

fn opt_text(value: Option<&str>) -> SqlValue {
    value.map_or(SqlValue::null(), SqlValue::text)
}

/// Insert a new job. Always lands `queued` — lifecycle columns are not
/// caller-settable.
pub async fn insert(write_actor: &WriteActorHandle, new: &NewJob) -> Result<Job, ModelError> {
    write_actor
        .insert(
            WritePriority::High,
            TableName::Jobs,
            vec![
                "id",
                "kind",
                "subject",
                "config",
                "status",
                "priority",
                "available_at",
                "attempts",
                "max_attempts",
                "interruptions",
                "max_interruptions",
                "dedupe_key",
                "owner_user_id",
                "cancel_requested",
                "created_at",
                "updated_at",
            ],
            vec![
                text(&new.id),
                text(&new.kind),
                opt_text(new.subject.as_deref()),
                text(&new.config),
                text(JobStatus::Queued.as_str()),
                SqlValue::integer(new.priority),
                SqlValue::integer(new.available_at),
                SqlValue::integer(0),
                SqlValue::integer(new.max_attempts),
                SqlValue::integer(0),
                SqlValue::integer(new.max_interruptions),
                opt_text(new.dedupe_key.as_deref()),
                opt_text(new.owner_user_id.as_ref().map(|id| id.as_str())),
                SqlValue::integer(0),
                SqlValue::integer(new.created_at),
                SqlValue::integer(new.created_at),
            ],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(Job {
        id: new.id.clone(),
        kind: new.kind.clone(),
        subject: new.subject.clone(),
        config: new.config.clone(),
        status: JobStatus::Queued,
        priority: new.priority,
        available_at: new.available_at,
        attempts: 0,
        max_attempts: new.max_attempts,
        interruptions: 0,
        max_interruptions: new.max_interruptions,
        dedupe_key: new.dedupe_key.clone(),
        owner_user_id: new.owner_user_id.clone(),
        progress_done: None,
        progress_total: None,
        progress_unit: None,
        progress_rate: None,
        waiting_reason: None,
        error: None,
        cancel_requested: false,
        created_at: new.created_at,
        started_at: None,
        finished_at: None,
        updated_at: new.created_at,
    })
}

/// Delete one job (its runs cascade).
pub async fn delete_by_id(write_actor: &WriteActorHandle, id: JobId) -> Result<bool, ModelError> {
    let rows = write_actor
        .delete(
            WritePriority::High,
            TableName::Jobs,
            vec!["id"],
            vec![text(&id)],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(rows > 0)
}

pub async fn find_by_id(pool: &SqlitePool, id: &JobId) -> Result<Option<Job>, ModelError> {
    let mut query = sqlx::QueryBuilder::<Sqlite>::new("SELECT ");
    query.push(JOB_COLUMNS);
    query.push(" FROM jobs WHERE id = ");
    query.push_bind(id.as_str());
    query
        .build_query_as::<Job>()
        .fetch_optional(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// The active job carrying `dedupe_key`, if any.
///
/// The partial unique index only covers active rows, so a terminal job with the
/// same key never matches — callers then check for a reusable artifact.
pub async fn find_active_by_dedupe_key(
    pool: &SqlitePool,
    dedupe_key: &str,
) -> Result<Option<Job>, ModelError> {
    let mut query = sqlx::QueryBuilder::<Sqlite>::new("SELECT ");
    query.push(JOB_COLUMNS);
    query.push(" FROM jobs WHERE dedupe_key = ");
    query.push_bind(dedupe_key);
    query.push(" AND status IN ('queued', 'running') LIMIT 1");
    query
        .build_query_as::<Job>()
        .fetch_optional(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Claim the next runnable job of one of `kinds`, or `None` when there is no
/// eligible work. Reads a small candidate window in dispatch order, then claims
/// with a **guarded** update (`status = 'queued'`): losing the guard means
/// another claimant won, so the next candidate is tried. The claim increments
/// `attempts`, so a claim that produces no verdict is undone by
/// [`requeue_after_interruption`].
pub async fn claim_next(
    pool: &SqlitePool,
    write_actor: &WriteActorHandle,
    kinds: &[&str],
    now: i64,
) -> Result<Option<Job>, ModelError> {
    if kinds.is_empty() {
        return Ok(None);
    }

    let mut query = sqlx::QueryBuilder::<Sqlite>::new(format!(
        "SELECT {JOB_COLUMNS} FROM jobs WHERE status = 'queued' AND available_at <= "
    ));
    query.push_bind(now);
    query.push(" AND kind IN (");
    let mut separated = query.separated(", ");
    for kind in kinds {
        separated.push_bind(*kind);
    }
    separated.push_unseparated(") ORDER BY priority DESC, available_at ASC, created_at ASC LIMIT ");
    query.push_bind(CLAIM_CANDIDATES);

    let candidates = query
        .build_query_as::<Job>()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    for candidate in candidates {
        let claimed = write_actor
            .update(
                WritePriority::High,
                TableName::Jobs,
                vec![
                    "status",
                    "started_at",
                    "attempts",
                    "waiting_reason",
                    "updated_at",
                ],
                vec![
                    text(JobStatus::Running.as_str()),
                    SqlValue::integer(now),
                    SqlValue::integer(candidate.attempts.saturating_add(1)),
                    SqlValue::null(),
                    SqlValue::integer(now),
                ],
                vec!["id", "status"],
                vec![text(&candidate.id), text(JobStatus::Queued.as_str())],
            )
            .await
            .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
        if claimed == 1 {
            // The guarded update told us exactly what changed; rebuilding the
            // row avoids a third round trip and a wide re-decode.
            let mut claimed = candidate;
            claimed.status = JobStatus::Running;
            claimed.started_at = Some(now);
            claimed.attempts = claimed.attempts.saturating_add(1);
            claimed.waiting_reason = None;
            claimed.updated_at = now;
            return Ok(Some(claimed));
        }
    }
    Ok(None)
}

/// Record a parked reason on a `queued` job (`None` clears it).
pub async fn set_waiting_reason(
    write_actor: &WriteActorHandle,
    id: &JobId,
    reason: Option<crate::WaitingReason>,
    now: i64,
) -> Result<bool, ModelError> {
    let rows = write_actor
        .update(
            WritePriority::Low,
            TableName::Jobs,
            vec!["waiting_reason", "updated_at"],
            vec![opt_text(reason.map(|r| r.as_str())), SqlValue::integer(now)],
            vec!["id", "status"],
            vec![text(id), text(JobStatus::Queued.as_str())],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(rows == 1)
}

/// Write a running job's progress cursor; no-op unless the job is `running`.
/// Callers throttle this (≤ 1/s) and use the low-priority lane so progress never
/// sits in front of request-path writes.
pub async fn set_progress(
    write_actor: &WriteActorHandle,
    id: &JobId,
    progress: &JobProgress,
    now: i64,
) -> Result<bool, ModelError> {
    let rows = write_actor
        .update(
            WritePriority::Low,
            TableName::Jobs,
            vec![
                "progress_done",
                "progress_total",
                "progress_unit",
                "progress_rate",
                "updated_at",
            ],
            vec![
                SqlValue::integer(progress.done),
                SqlValue::opt_integer(progress.total),
                opt_text(Some(progress.unit.as_str())),
                SqlValue::opt_real(progress.rate),
                SqlValue::integer(now),
            ],
            vec!["id", "status"],
            vec![text(id), text(JobStatus::Running.as_str())],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(rows == 1)
}

/// Record a terminal verdict for a running job.
///
/// Returns `false` when the guard did not match — the job was cancelled (or
/// otherwise transitioned) under the handler — so the verdict is discarded.
pub async fn finish(
    write_actor: &WriteActorHandle,
    id: &JobId,
    status: JobStatus,
    error: Option<&str>,
    now: i64,
) -> Result<bool, ModelError> {
    if !status.is_terminal() {
        return Err(ModelError::DatabaseError(
            "finish expects a terminal job status".to_owned(),
        ));
    }
    let rows = write_actor
        .update(
            WritePriority::Low,
            TableName::Jobs,
            vec![
                "status",
                "error",
                "finished_at",
                "waiting_reason",
                "updated_at",
            ],
            vec![
                text(status.as_str()),
                opt_text(error),
                SqlValue::integer(now),
                SqlValue::null(),
                SqlValue::integer(now),
            ],
            vec!["id", "status"],
            vec![text(id), text(JobStatus::Running.as_str())],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(rows == 1)
}

/// Cancel a job that has not been claimed yet. Returns `false` when it was
/// already running (use [`request_cancel`]) or terminal.
pub async fn cancel_queued(
    write_actor: &WriteActorHandle,
    id: &JobId,
    now: i64,
) -> Result<bool, ModelError> {
    let rows = write_actor
        .update(
            WritePriority::High,
            TableName::Jobs,
            vec!["status", "finished_at", "waiting_reason", "updated_at"],
            vec![
                text(JobStatus::Cancelled.as_str()),
                SqlValue::integer(now),
                SqlValue::null(),
                SqlValue::integer(now),
            ],
            vec!["id", "status"],
            vec![text(id), text(JobStatus::Queued.as_str())],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(rows == 1)
}

/// Ask a running job to stop. Cooperative: the handler observes
/// `cancel_requested` (via its token) and exits. The flag is persisted so a
/// cancel that races a restart still wins at boot reconciliation.
pub async fn request_cancel(
    write_actor: &WriteActorHandle,
    id: &JobId,
    now: i64,
) -> Result<bool, ModelError> {
    let rows = write_actor
        .update(
            WritePriority::High,
            TableName::Jobs,
            vec!["cancel_requested", "updated_at"],
            vec![SqlValue::integer(1), SqlValue::integer(now)],
            vec!["id", "status"],
            vec![text(id), text(JobStatus::Running.as_str())],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(rows == 1)
}

/// Record a terminal state for a run lost to process death.
///
/// The claim produced no verdict, so `attempts` is undone and `interruptions`
/// incremented in the same guarded transition.
#[allow(clippy::too_many_arguments)]
pub async fn finish_interrupted(
    write_actor: &WriteActorHandle,
    id: &JobId,
    status: JobStatus,
    error: Option<&str>,
    attempts: i64,
    interruptions: i64,
    now: i64,
) -> Result<bool, ModelError> {
    if !status.is_terminal() {
        return Err(ModelError::DatabaseError(
            "finish_interrupted expects a terminal job status".to_owned(),
        ));
    }
    let rows = write_actor
        .update(
            WritePriority::Low,
            TableName::Jobs,
            vec![
                "status",
                "attempts",
                "interruptions",
                "error",
                "finished_at",
                "waiting_reason",
                "updated_at",
            ],
            vec![
                text(status.as_str()),
                SqlValue::integer(attempts.max(0)),
                SqlValue::integer(interruptions.max(0)),
                opt_text(error),
                SqlValue::integer(now),
                SqlValue::null(),
                SqlValue::integer(now),
            ],
            vec!["id", "status"],
            vec![text(id), text(JobStatus::Running.as_str())],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(rows == 1)
}

/// Put a job back in the queue after a claim was lost to process death.
///
/// `attempts` is decremented (the lost claim produced no verdict) and
/// `interruptions` incremented, bounded by `max_interruptions` in the engine.
/// Returns `false` if the row is no longer `running` — e.g. a cancel landed first.
pub async fn requeue_after_interruption(
    write_actor: &WriteActorHandle,
    id: &JobId,
    attempts: i64,
    interruptions: i64,
    now: i64,
) -> Result<bool, ModelError> {
    let rows = write_actor
        .update(
            WritePriority::High,
            TableName::Jobs,
            vec![
                "status",
                "attempts",
                "interruptions",
                "started_at",
                "available_at",
                "updated_at",
            ],
            vec![
                text(JobStatus::Queued.as_str()),
                SqlValue::integer(attempts.max(0)),
                SqlValue::integer(interruptions),
                SqlValue::null(),
                SqlValue::integer(now),
                SqlValue::integer(now),
            ],
            vec!["id", "status"],
            vec![text(id), text(JobStatus::Running.as_str())],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(rows == 1)
}

/// Reset a terminally failed/cancelled job for a manual retry: same row (id,
/// dedupe key and domain link stay stable) with fresh budgets and a cleared
/// cursor; history stays in `job_runs`. Returns `false` for any other status.
pub async fn reset_for_retry(
    pool: &SqlitePool,
    write_actor: &WriteActorHandle,
    id: &JobId,
    now: i64,
) -> Result<bool, ModelError> {
    let Some(job) = find_by_id(pool, id).await? else {
        return Ok(false);
    };
    if !matches!(job.status, JobStatus::Failed | JobStatus::Cancelled) {
        return Ok(false);
    }
    let rows = write_actor
        .update(
            WritePriority::High,
            TableName::Jobs,
            vec![
                "status",
                "attempts",
                "interruptions",
                "error",
                "progress_done",
                "progress_total",
                "progress_unit",
                "progress_rate",
                "waiting_reason",
                "cancel_requested",
                "started_at",
                "finished_at",
                "available_at",
                "updated_at",
            ],
            vec![
                text(JobStatus::Queued.as_str()),
                SqlValue::integer(0),
                SqlValue::integer(0),
                SqlValue::null(),
                SqlValue::null(),
                SqlValue::null(),
                SqlValue::null(),
                SqlValue::null(),
                SqlValue::null(),
                SqlValue::integer(0),
                SqlValue::null(),
                SqlValue::null(),
                SqlValue::integer(now),
                SqlValue::integer(now),
            ],
            vec!["id", "status"],
            vec![text(id), text(job.status.as_str())],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(rows == 1)
}

/// Batch lookup of jobs by id (keeps download lists free of N+1 queries).
pub async fn find_by_ids(pool: &SqlitePool, ids: &[JobId]) -> Result<Vec<Job>, ModelError> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let mut query = sqlx::QueryBuilder::<Sqlite>::new("SELECT ");
    query.push(JOB_COLUMNS);
    query.push(" FROM jobs WHERE id IN (");
    let mut separated = query.separated(", ");
    for id in ids {
        separated.push_bind(id.to_string());
    }
    separated.push_unseparated(")");
    query
        .build_query_as::<Job>()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// One count per status across all retained jobs (admin queue summary).
pub async fn count_by_status(pool: &SqlitePool) -> Result<Vec<(String, i64)>, ModelError> {
    struct StatusCount {
        status: String,
        count: i64,
    }
    let rows = sqlx::query_as!(
        StatusCount,
        "SELECT status AS \"status!: String\", COUNT(*) AS \"count!: i64\" \
         FROM jobs GROUP BY status"
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(rows
        .into_iter()
        .map(|row| (row.status, row.count))
        .collect())
}

/// Queued jobs parked behind a deliberate gate.
pub async fn count_waiting(pool: &SqlitePool) -> Result<i64, ModelError> {
    sqlx::query_scalar!(
        "SELECT COUNT(*) AS \"count!: i64\" \
         FROM jobs WHERE status = 'queued' AND waiting_reason IS NOT NULL"
    )
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Distinct kinds present in the retained history (the queue's kind filter).
pub async fn distinct_kinds(pool: &SqlitePool) -> Result<Vec<String>, ModelError> {
    sqlx::query_scalar!("SELECT DISTINCT kind AS \"kind!: String\" FROM jobs ORDER BY kind")
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Every `running` row — the boot-reconciliation input.
pub async fn find_running(pool: &SqlitePool) -> Result<Vec<Job>, ModelError> {
    let mut query = sqlx::QueryBuilder::<Sqlite>::new("SELECT ");
    query.push(JOB_COLUMNS);
    query.push(" FROM jobs WHERE status = 'running'");
    query
        .build_query_as::<Job>()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Active scan-fed probe jobs (item `probe` or bulk `probe_scan`) created by
/// one scan run (origin=scan, matching library and generation), for scan
/// cancellation to transition queued rows and signal the running job's token.
pub async fn find_active_scan_probe_jobs(
    pool: &SqlitePool,
    origin: &str,
    library_id: &str,
    generation: Option<u64>,
) -> Result<Vec<ScanProbeJobRef>, ModelError> {
    sqlx::query_as!(
        ScanProbeJobRef,
        "SELECT id AS \"id!: JobId\", status AS \"status!: JobStatus\" FROM jobs \
          WHERE kind IN ('probe', 'probe_scan') AND status IN ('queued', 'running') \
            AND json_extract(config, '$.origin') = ?1 \
            AND json_extract(config, '$.library_id') = ?2 \
            AND (?3 IS NULL OR CAST(json_extract(config, '$.generation') AS INTEGER) = ?3)",
        origin,
        library_id,
        generation.map(|value| value as i64)
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Queue depth + earliest availability — initialises the dispatcher signal and
/// lets it sleep with zero DB traffic when the queue is empty.
pub async fn queued_stats(pool: &SqlitePool) -> Result<QueuedStats, ModelError> {
    sqlx::query_as!(
        QueuedStats,
        "SELECT COUNT(*) AS \"queued!: i64\", MIN(available_at) AS \"min_available_at?: i64\" \
         FROM jobs WHERE status = 'queued'"
    )
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// The next claimable candidate for `kinds`, read without claiming it, so a
/// parked job can be marked before anything is dispatched.
pub async fn next_candidate(
    pool: &SqlitePool,
    kinds: &[&str],
    now: i64,
) -> Result<Option<Job>, ModelError> {
    if kinds.is_empty() {
        return Ok(None);
    }
    let mut query = sqlx::QueryBuilder::<Sqlite>::new("SELECT ");
    query.push(JOB_COLUMNS);
    query.push(" FROM jobs WHERE status = 'queued' AND available_at <= ");
    query.push_bind(now);
    query.push(" AND kind IN (");
    let mut separated = query.separated(", ");
    for kind in kinds {
        separated.push_bind(*kind);
    }
    separated
        .push_unseparated(") ORDER BY priority DESC, available_at ASC, created_at ASC LIMIT 1");
    query
        .build_query_as::<Job>()
        .fetch_optional(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Queued job ids of `kind` (bounded) — used to stamp the parked reason.
pub async fn queued_ids_for_kind(
    pool: &SqlitePool,
    kind: &str,
    limit: i64,
) -> Result<Vec<JobId>, ModelError> {
    sqlx::query_scalar!(
        "SELECT id AS \"id!: String\" FROM jobs WHERE kind = ?1 AND status = 'queued' \
         ORDER BY priority DESC, created_at ASC LIMIT ?2",
        kind,
        limit.clamp(1, 500)
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?
    .into_iter()
    .map(|id| JobId::parse_str(&id).map_err(|e| ModelError::DatabaseError(e.to_string())))
    .collect()
}

/// Clear the parked reason only on rows that have one (the gate opened again).
///
/// One UPDATE for every parked row of a kind: a per-row loop would serialise
/// the single writer across hundreds of queued rows.
pub async fn clear_waiting_reason(
    write_actor: &WriteActorHandle,
    kind: &str,
    now: i64,
) -> Result<u64, ModelError> {
    write_actor
        .clear_waiting_reason(kind.to_owned(), now)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Requeue a failed running attempt after a backoff delay (automatic retry).
pub async fn requeue_for_retry(
    write_actor: &WriteActorHandle,
    id: &JobId,
    available_at: i64,
    error: Option<&str>,
    now: i64,
) -> Result<bool, ModelError> {
    let rows = write_actor
        .update(
            WritePriority::Low,
            TableName::Jobs,
            vec![
                "status",
                "available_at",
                "error",
                "waiting_reason",
                "cancel_requested",
                "updated_at",
            ],
            vec![
                text(JobStatus::Queued.as_str()),
                SqlValue::integer(available_at),
                opt_text(error),
                SqlValue::null(),
                SqlValue::integer(0),
                SqlValue::integer(now),
            ],
            vec!["id", "status"],
            vec![text(id), text(JobStatus::Running.as_str())],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(rows == 1)
}

/// Whether a job row exists (a cheap 404 probe).
pub async fn exists(pool: &SqlitePool, id: &JobId) -> Result<bool, ModelError> {
    let found = sqlx::query_scalar!(
        "SELECT 1 AS \"found!: i64\" FROM jobs WHERE id = ?1",
        id.as_str()
    )
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(found.is_some())
}

pub async fn find_by_id_with_owner(
    pool: &SqlitePool,
    id: &JobId,
) -> Result<Option<JobListRow>, ModelError> {
    sqlx::query_as!(
        JobListRow,
        "SELECT jobs.id AS \"id!: JobId\", jobs.kind AS \"kind!: String\", \
                jobs.subject AS \"subject?: String\", \
                m.title AS \"subject_title?: String\", \
                jobs.status AS \"status!: JobStatus\", \
                jobs.priority AS \"priority!: i64\", \
                jobs.attempts AS \"attempts!: i64\", \
                jobs.max_attempts AS \"max_attempts!: i64\", \
                jobs.interruptions AS \"interruptions!: i64\", \
                jobs.max_interruptions AS \"max_interruptions!: i64\", \
                jobs.owner_user_id AS \"owner_user_id?: UserId\", \
                u.username AS \"owner_username?: String\", \
                jobs.progress_done AS \"progress_done?: i64\", \
                jobs.progress_total AS \"progress_total?: i64\", \
                jobs.progress_unit AS \"progress_unit?: ProgressUnit\", \
                jobs.progress_rate AS \"progress_rate?: f64\", \
                jobs.waiting_reason AS \"waiting_reason?: WaitingReason\", \
                jobs.error AS \"error?: String\", \
                jobs.created_at AS \"created_at!: i64\", \
                jobs.started_at AS \"started_at?: i64\", \
                jobs.finished_at AS \"finished_at?: i64\" \
         FROM jobs LEFT JOIN users u ON u.id = jobs.owner_user_id \
         LEFT JOIN media_metadata m ON m.media_item_id = jobs.subject \
         WHERE jobs.id = ?1",
        id.as_str()
    )
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Number of recorded attempts for a job (the next run index).
pub async fn count_runs(pool: &SqlitePool, job_id: &JobId) -> Result<i64, ModelError> {
    sqlx::query_scalar!(
        "SELECT COUNT(*) AS \"count!: i64\" FROM job_runs WHERE job_id = ?1",
        job_id.as_str()
    )
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Delete terminal jobs finished before `before` (bounded per pass).
///
/// `job_runs` disappears via `ON DELETE CASCADE`. Callers must not prune rows
/// still referenced by a live artifact.
pub async fn prune_terminal(
    write_actor: &WriteActorHandle,
    before: i64,
    limit: i64,
) -> Result<usize, ModelError> {
    write_actor
        .prune_jobs_before(before, limit)
        .await
        .map(|rows| rows as usize)
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

pub async fn prune_runs(
    write_actor: &WriteActorHandle,
    job_id: &JobId,
    keep: i64,
) -> Result<usize, ModelError> {
    write_actor
        .prune_job_runs(job_id.as_str().to_owned(), keep)
        .await
        .map(|rows| rows as usize)
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Cap for a `job_runs` page request — the API passes user input through.
const MAX_RUNS_LIMIT: i64 = 200;

/// Append the filter clause; `WHERE 1 = 1` keeps every `AND` unconditional.
///
/// Every predicate is qualified with `jobs.` because `list` joins
/// `media_metadata`, which has its own `status` column.
fn push_filters(query: &mut sqlx::QueryBuilder<Sqlite>, filter: &JobFilter) {
    query.push(" WHERE 1 = 1");
    if let Some(status) = filter.status {
        query.push(" AND jobs.status = ");
        query.push_bind(status.as_str());
    }
    if let Some(kind) = &filter.kind {
        query.push(" AND jobs.kind = ");
        query.push_bind(kind.clone());
    }
    if let Some(owner) = &filter.owner_user_id {
        query.push(" AND jobs.owner_user_id = ");
        query.push_bind(owner.clone());
    }
}

/// Admin list, newest first, with the owning account's name.
pub async fn list(pool: &SqlitePool, filter: &JobFilter) -> Result<Vec<JobListRow>, ModelError> {
    let limit = if filter.limit <= 0 {
        DEFAULT_LIMIT
    } else {
        filter.limit.min(MAX_LIMIT)
    };
    let mut query = sqlx::QueryBuilder::<Sqlite>::new(
        "SELECT jobs.id, jobs.kind, jobs.subject, m.title AS subject_title, jobs.status, \
                jobs.priority, jobs.attempts, jobs.max_attempts, jobs.interruptions, \
                jobs.max_interruptions, jobs.owner_user_id, u.username AS owner_username, \
                jobs.progress_done, jobs.progress_total, jobs.progress_unit, jobs.progress_rate, \
                jobs.waiting_reason, jobs.error, jobs.created_at, jobs.started_at, \
                jobs.finished_at \
         FROM jobs LEFT JOIN users u ON u.id = jobs.owner_user_id \
         LEFT JOIN media_metadata m ON m.media_item_id = jobs.subject",
    );
    push_filters(&mut query, filter);
    query.push(" ORDER BY jobs.created_at DESC, jobs.id DESC LIMIT ");
    query.push_bind(limit);
    query.push(" OFFSET ");
    query.push_bind(filter.offset.max(0));
    query
        .build_query_as::<JobListRow>()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Total rows matching `filter` (ignoring its paging) — the list's page count.
pub async fn count(pool: &SqlitePool, filter: &JobFilter) -> Result<i64, ModelError> {
    let mut query = sqlx::QueryBuilder::<Sqlite>::new("SELECT COUNT(*) FROM jobs");
    push_filters(&mut query, filter);
    query
        .build_query_scalar::<i64>()
        .fetch_one(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

pub async fn insert_run(write_actor: &WriteActorHandle, run: &NewJobRun) -> Result<(), ModelError> {
    write_actor
        .insert(
            WritePriority::Low,
            TableName::JobRuns,
            vec![
                "id",
                "job_id",
                "attempt",
                "started_at",
                "finished_at",
                "status",
                "error",
                "summary",
            ],
            vec![
                text(&run.id),
                text(&run.job_id),
                SqlValue::integer(run.attempt),
                SqlValue::integer(run.started_at),
                SqlValue::opt_integer(run.finished_at),
                text(&run.status),
                opt_text(run.error.as_deref()),
                opt_text(run.summary.as_deref()),
            ],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}

/// The most recent runs of a job (newest first).
pub async fn recent_runs(
    pool: &SqlitePool,
    job_id: &JobId,
    limit: i64,
) -> Result<Vec<JobRun>, ModelError> {
    sqlx::query_as!(
        JobRun,
        "SELECT id AS \"id!: JobRunId\", job_id AS \"job_id!: JobId\", \
                attempt AS \"attempt!: i64\", started_at AS \"started_at!: i64\", \
                finished_at AS \"finished_at?: i64\", status AS \"status!: String\", \
                error AS \"error?: String\", summary AS \"summary?: String\" \
         FROM job_runs WHERE job_id = ?1 \
         ORDER BY started_at DESC, attempt DESC, id DESC LIMIT ?2",
        job_id.as_str(),
        limit.clamp(1, MAX_RUNS_LIMIT)
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}
