//! Scheduled-task repository — typed access to `scheduled_tasks`/`task_runs`.

use super::model::{NewScheduledTask, NewTaskRun, ScheduledTask, TaskRun};
use crate::models::error::ModelError;
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WritePriority};
use crate::ScheduledTaskId;
use sqlx::SqlitePool;

/// One run's outcome, fed to [`mark_run`].
#[derive(Debug, Clone)]
pub struct RunOutcome {
    pub last_run_at: i64,
    pub next_run_at: i64,
    pub status: &'static str,
    pub error: Option<String>,
    pub duration_ms: i64,
    /// The task's consecutive-failure count *after* this run.
    pub consecutive_failures: i64,
}

fn text(value: impl ToString) -> SqlValue {
    SqlValue::text(value.to_string())
}

fn opt_text(value: Option<&str>) -> SqlValue {
    value.map_or(SqlValue::null(), SqlValue::text)
}

/// Insert a new scheduled task.
pub async fn insert(
    write_actor: &WriteActorHandle,
    new: &NewScheduledTask,
) -> Result<ScheduledTask, ModelError> {
    write_actor
        .insert(
            WritePriority::High,
            TableName::ScheduledTasks,
            vec![
                "id",
                "kind",
                "subject",
                "config",
                "schedule",
                "enabled",
                "next_run_at",
                "created_at",
                "updated_at",
            ],
            vec![
                text(&new.id),
                text(&new.kind),
                opt_text(new.subject.as_deref()),
                text(&new.config),
                text(&new.schedule),
                SqlValue::integer(if new.enabled { 1 } else { 0 }),
                SqlValue::opt_integer(new.next_run_at),
                SqlValue::integer(new.created_at),
                SqlValue::integer(new.updated_at),
            ],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(ScheduledTask {
        id: new.id.clone(),
        kind: new.kind.clone(),
        subject: new.subject.clone(),
        config: new.config.clone(),
        schedule: new.schedule.clone(),
        enabled: new.enabled,
        next_run_at: new.next_run_at,
        last_run_at: None,
        last_status: None,
        last_error: None,
        last_duration_ms: None,
        consecutive_failures: 0,
        created_at: new.created_at,
        updated_at: new.updated_at,
    })
}

/// Find a task by id.
pub async fn find_by_id(
    pool: &SqlitePool,
    id: &ScheduledTaskId,
) -> Result<Option<ScheduledTask>, ModelError> {
    sqlx::query_as::<_, ScheduledTask>(
        "SELECT id, kind, subject, config, schedule, enabled, next_run_at, last_run_at, \
                last_status, last_error, last_duration_ms, consecutive_failures, \
                created_at, updated_at \
         FROM scheduled_tasks WHERE id = ?1",
    )
    .bind(id.to_string())
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find a task by kind + subject (`subject IS NULL` matches globals).
pub async fn find_by_kind_subject(
    pool: &SqlitePool,
    kind: &str,
    subject: Option<&str>,
) -> Result<Option<ScheduledTask>, ModelError> {
    sqlx::query_as::<_, ScheduledTask>(
        "SELECT id, kind, subject, config, schedule, enabled, next_run_at, last_run_at, \
                last_status, last_error, last_duration_ms, consecutive_failures, \
                created_at, updated_at \
         FROM scheduled_tasks WHERE kind = ?1 AND subject IS ?2",
    )
    .bind(kind)
    .bind(subject)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Every task, kind-ordered.
pub async fn list(pool: &SqlitePool) -> Result<Vec<ScheduledTask>, ModelError> {
    sqlx::query_as::<_, ScheduledTask>(
        "SELECT id, kind, subject, config, schedule, enabled, next_run_at, last_run_at, \
                last_status, last_error, last_duration_ms, consecutive_failures, \
                created_at, updated_at \
         FROM scheduled_tasks ORDER BY kind, subject",
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Every task of one kind.
pub async fn list_kind(pool: &SqlitePool, kind: &str) -> Result<Vec<ScheduledTask>, ModelError> {
    sqlx::query_as::<_, ScheduledTask>(
        "SELECT id, kind, subject, config, schedule, enabled, next_run_at, last_run_at, \
                last_status, last_error, last_duration_ms, consecutive_failures, \
                created_at, updated_at \
         FROM scheduled_tasks WHERE kind = ?1 ORDER BY subject",
    )
    .bind(kind)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Enabled tasks due at or before `now` (null `next_run_at` counts as due).
pub async fn list_due(pool: &SqlitePool, now: i64) -> Result<Vec<ScheduledTask>, ModelError> {
    sqlx::query_as::<_, ScheduledTask>(
        "SELECT id, kind, subject, config, schedule, enabled, next_run_at, last_run_at, \
                last_status, last_error, last_duration_ms, consecutive_failures, \
                created_at, updated_at \
         FROM scheduled_tasks \
         WHERE enabled = 1 AND (next_run_at IS NULL OR next_run_at <= ?1)",
    )
    .bind(now)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Replace a task's schedule/enabled/next-run (the admin edit path).
pub async fn update_schedule(
    write_actor: &WriteActorHandle,
    id: &ScheduledTaskId,
    schedule: &str,
    enabled: bool,
    next_run_at: i64,
    now: i64,
) -> Result<(), ModelError> {
    write_actor
        .update(
            WritePriority::High,
            TableName::ScheduledTasks,
            vec!["schedule", "enabled", "next_run_at", "updated_at"],
            vec![
                text(schedule),
                SqlValue::integer(if enabled { 1 } else { 0 }),
                SqlValue::integer(next_run_at),
                SqlValue::integer(now),
            ],
            vec!["id"],
            vec![text(id)],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}

/// Enable or disable a task.
pub async fn set_enabled(
    write_actor: &WriteActorHandle,
    id: &ScheduledTaskId,
    enabled: bool,
    now: i64,
) -> Result<(), ModelError> {
    write_actor
        .update(
            WritePriority::High,
            TableName::ScheduledTasks,
            vec!["enabled", "updated_at"],
            vec![
                SqlValue::integer(if enabled { 1 } else { 0 }),
                SqlValue::integer(now),
            ],
            vec!["id"],
            vec![text(id)],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}

/// Record the outcome of one run: stamps, status, and failure counter.
pub async fn mark_run(
    write_actor: &WriteActorHandle,
    id: &ScheduledTaskId,
    outcome: &RunOutcome,
) -> Result<(), ModelError> {
    write_actor
        .update(
            WritePriority::Low,
            TableName::ScheduledTasks,
            vec![
                "last_run_at",
                "next_run_at",
                "last_status",
                "last_error",
                "last_duration_ms",
                "consecutive_failures",
                "updated_at",
            ],
            vec![
                SqlValue::integer(outcome.last_run_at),
                SqlValue::integer(outcome.next_run_at),
                text(outcome.status),
                opt_text(outcome.error.as_deref()),
                SqlValue::integer(outcome.duration_ms),
                SqlValue::integer(outcome.consecutive_failures),
                SqlValue::integer(outcome.last_run_at),
            ],
            vec!["id"],
            vec![text(id)],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}

/// Delete a task (its runs cascade).
pub async fn delete(
    write_actor: &WriteActorHandle,
    id: &ScheduledTaskId,
) -> Result<(), ModelError> {
    write_actor
        .delete(
            WritePriority::High,
            TableName::ScheduledTasks,
            vec!["id"],
            vec![text(id)],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}

/// Delete every task for a (kind, subject) — the service cascade on owner
/// delete.
pub async fn delete_by_kind_subject(
    write_actor: &WriteActorHandle,
    kind: &str,
    subject: &str,
) -> Result<(), ModelError> {
    write_actor
        .delete(
            WritePriority::High,
            TableName::ScheduledTasks,
            vec!["kind", "subject"],
            vec![text(kind), text(subject)],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}

/// Append a run-history row.
pub async fn insert_run(
    write_actor: &WriteActorHandle,
    run: &NewTaskRun,
) -> Result<(), ModelError> {
    write_actor
        .insert(
            WritePriority::Low,
            TableName::TaskRuns,
            vec![
                "id",
                "task_id",
                "started_at",
                "finished_at",
                "status",
                "summary",
                "error",
            ],
            vec![
                text(&run.id),
                text(&run.task_id),
                SqlValue::integer(run.started_at),
                SqlValue::integer(run.finished_at),
                text(&run.status),
                opt_text(run.summary.as_deref()),
                opt_text(run.error.as_deref()),
            ],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}

/// The most recent runs (newest first), optionally scoped to a task.
pub async fn recent_runs(
    pool: &SqlitePool,
    task_id: Option<&ScheduledTaskId>,
    limit: i64,
) -> Result<Vec<TaskRun>, ModelError> {
    match task_id {
        Some(id) => {
            sqlx::query_as::<_, TaskRun>(
                "SELECT id, task_id, started_at, finished_at, status, summary, error \
             FROM task_runs WHERE task_id = ?1 ORDER BY started_at DESC LIMIT ?2",
            )
            .bind(id.to_string())
            .bind(limit)
            .fetch_all(pool)
            .await
        }
        None => {
            sqlx::query_as::<_, TaskRun>(
                "SELECT id, task_id, started_at, finished_at, status, summary, error \
             FROM task_runs ORDER BY started_at DESC LIMIT ?1",
            )
            .bind(limit)
            .fetch_all(pool)
            .await
        }
    }
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}
