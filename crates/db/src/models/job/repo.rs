//! On-demand job repository — typed access to `jobs`/`job_runs`.
//!
//! All reads go through the pool; every write goes through the single-writer
//! actor. State transitions are **guarded** on the expected current status, so
//! a cancellation that lands between a handler finishing and the engine
//! recording the verdict can never be overwritten.

use super::model::{
    Job, JobFilter, JobListRow, JobProgress, JobRun, NewJob, NewJobRun, QueuedStats,
};
use crate::models::error::ModelError;
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WritePriority};
use crate::{JobId, JobStatus};
use sqlx::{Sqlite, SqlitePool};

/// The full column list, spelled once. `sqlx::FromRow` maps by name, so the
/// order is the schema's for readability only.
const JOB_COLUMNS: &str = "id, kind, subject, config, status, priority, available_at, attempts, \
     max_attempts, interruptions, max_interruptions, dedupe_key, owner_user_id, progress_done, \
     progress_total, progress_unit, progress_rate, waiting_reason, error, cancel_requested, \
     created_at, started_at, finished_at, updated_at";

/// How many claim candidates to read before giving up. One is enough today
/// (the dispatcher claims sequentially); the small window keeps the guarded
/// update retry-free if a future second claimant races.
const CLAIM_CANDIDATES: i64 = 8;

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

/// Find a job by id.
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
/// eligible work.
///
/// Reads a small candidate window in dispatch order, then takes it with a
/// **guarded** update (`status = 'queued'`). Losing the guard means another
/// claimant won that row; the next candidate is tried. `attempts` is
/// incremented by the claim, so a claim that produces no verdict is undone by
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
            return find_by_id(pool, &candidate.id).await;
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

/// Write a running job's progress cursor. No-op unless the job is `running`.
///
/// Callers throttle this (≤ 1/s) and use the low-priority lane: progress must
/// never sit in front of request-path writes.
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
/// otherwise transitioned) under the handler, so the verdict is discarded.
pub async fn finish(
    write_actor: &WriteActorHandle,
    id: &JobId,
    status: JobStatus,
    error: Option<&str>,
    now: i64,
) -> Result<bool, ModelError> {
    debug_assert!(status.is_terminal(), "finish expects a terminal status");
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
/// `cancel_requested` (via its token) and exits; the flag is persisted so a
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

/// Put a job back in the queue after a claim was lost to process death.
///
/// `attempts` is decremented because the lost claim produced no verdict;
/// `interruptions` is incremented and bounded by `max_interruptions` by the
/// engine. Returns `false` if the row is no longer `running` (e.g. a cancel
/// landed first).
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

/// Reset a terminally failed/cancelled job for a manual retry.
///
/// Same row (id, dedupe key, domain link stay stable), fresh budgets, cleared
/// cursor. History is preserved in `job_runs` by the engine before calling
/// this. Returns `false` for any status other than `failed`/`cancelled`.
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

/// Queue depth + earliest availability — initialises the dispatcher signal and
/// lets it sleep with zero DB traffic when the queue is empty.
pub async fn queued_stats(pool: &SqlitePool) -> Result<QueuedStats, ModelError> {
    sqlx::query_as::<_, QueuedStats>(
        "SELECT COUNT(*) AS queued, MIN(available_at) AS min_available_at \
         FROM jobs WHERE status = 'queued'",
    )
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// The next claimable candidate for `kinds`, read without claiming it.
///
/// Used to mark a parked job (politeness) before anything is dispatched, so the
/// admin UI can explain why queued work is waiting.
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

/// Clear the parked reason on every queued job of `kind` (the politeness gate
/// opened again).
pub async fn clear_waiting_reason(
    write_actor: &WriteActorHandle,
    kind: &str,
    now: i64,
) -> Result<u64, ModelError> {
    write_actor
        .update(
            WritePriority::Low,
            TableName::Jobs,
            vec!["waiting_reason", "updated_at"],
            vec![SqlValue::null(), SqlValue::integer(now)],
            vec!["kind", "status"],
            vec![text(kind), text(JobStatus::Queued.as_str())],
        )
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
                "updated_at",
            ],
            vec![
                text(JobStatus::Queued.as_str()),
                SqlValue::integer(available_at),
                opt_text(error),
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

/// Append a filter clause to a builder (`WHERE 1 = 1` keeps `AND`s simple).
fn push_filters(query: &mut sqlx::QueryBuilder<Sqlite>, filter: &JobFilter) {
    query.push(" WHERE 1 = 1");
    if let Some(status) = filter.status {
        query.push(" AND status = ");
        query.push_bind(status.as_str());
    }
    if let Some(kind) = &filter.kind {
        query.push(" AND kind = ");
        query.push_bind(kind.clone());
    }
    if let Some(owner) = &filter.owner_user_id {
        query.push(" AND owner_user_id = ");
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
        "SELECT jobs.id, jobs.kind, jobs.subject, jobs.status, jobs.priority, \
                jobs.attempts, jobs.max_attempts, jobs.interruptions, jobs.max_interruptions, \
                jobs.owner_user_id, u.username AS owner_username, jobs.progress_done, \
                jobs.progress_total, jobs.progress_unit, jobs.progress_rate, \
                jobs.waiting_reason, jobs.error, jobs.created_at, jobs.started_at, \
                jobs.finished_at \
         FROM jobs LEFT JOIN users u ON u.id = jobs.owner_user_id",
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

/// Append one attempt-history row.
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
    sqlx::query_as::<_, JobRun>(
        "SELECT id, job_id, attempt, started_at, finished_at, status, error, summary \
         FROM job_runs WHERE job_id = ?1 ORDER BY started_at DESC, id DESC LIMIT ?2",
    )
    .bind(job_id.as_str())
    .bind(limit.max(1))
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}
