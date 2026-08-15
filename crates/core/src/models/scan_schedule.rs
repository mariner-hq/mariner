//! Scan schedule model — one row per library.

use crate::domain::{LibraryId, ScanScheduleId};
use crate::models::error::ModelError;
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WriteCommand, WritePriority};
use sqlx::SqlitePool;
use tokio::sync::oneshot;

/// A per-library scan schedule.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct ScanSchedule {
    pub id: ScanScheduleId,
    pub library_id: LibraryId,
    pub enabled: bool,
    pub interval_minutes: i64,
    pub next_run_at: Option<i64>,
    pub last_run_at: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Fields for inserting/updating a schedule (one per library — the upsert
/// conflicts on `UNIQUE(library_id)`).
#[derive(Debug, Clone)]
pub struct UpsertScanSchedule {
    pub library_id: LibraryId,
    pub enabled: bool,
    pub interval_minutes: i64,
    pub next_run_at: Option<i64>,
    pub last_run_at: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Insert or replace the schedule for a library.
pub async fn upsert(
    write_actor: &WriteActorHandle,
    new: &UpsertScanSchedule,
) -> Result<ScanSchedule, ModelError> {
    let id = ScanScheduleId::new();
    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::GenericUpsert {
            table: TableName::ScanSchedules,
            columns: vec![
                "id",
                "library_id",
                "enabled",
                "interval_minutes",
                "next_run_at",
                "last_run_at",
                "created_at",
                "updated_at",
            ],
            values: vec![
                SqlValue::text(id.to_string()),
                SqlValue::text(new.library_id.to_string()),
                SqlValue::integer(if new.enabled { 1 } else { 0 }),
                SqlValue::integer(new.interval_minutes),
                SqlValue::opt_integer(new.next_run_at),
                SqlValue::opt_integer(new.last_run_at),
                SqlValue::integer(new.created_at),
                SqlValue::integer(new.updated_at),
            ],
            conflict_columns: vec!["library_id"],
            update_columns: vec![
                "enabled",
                "interval_minutes",
                "next_run_at",
                "last_run_at",
                "updated_at",
            ],
            reply: tx,
        })
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    rx.await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(ScanSchedule {
        id,
        library_id: new.library_id.clone(),
        enabled: new.enabled,
        interval_minutes: new.interval_minutes,
        next_run_at: new.next_run_at,
        last_run_at: new.last_run_at,
        created_at: new.created_at,
        updated_at: new.updated_at,
    })
}

/// The schedule for a library, if any.
pub async fn find_by_library_id(
    pool: &SqlitePool,
    library_id: LibraryId,
) -> Result<Option<ScanSchedule>, ModelError> {
    sqlx::query_as::<_, ScanSchedule>(
        "SELECT id, library_id, enabled, interval_minutes, next_run_at, last_run_at, \
                created_at, updated_at \
         FROM scan_schedules WHERE library_id = ?1",
    )
    .bind(library_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Every schedule, library-ordered.
pub async fn find_all(pool: &SqlitePool) -> Result<Vec<ScanSchedule>, ModelError> {
    sqlx::query_as::<_, ScanSchedule>(
        "SELECT id, library_id, enabled, interval_minutes, next_run_at, last_run_at, \
                created_at, updated_at \
         FROM scan_schedules ORDER BY library_id",
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Enabled schedules due at or before `now` (a null `next_run_at` counts as
/// due — the tick computes the first window).
pub async fn list_due(pool: &SqlitePool, now: i64) -> Result<Vec<ScanSchedule>, ModelError> {
    sqlx::query_as::<_, ScanSchedule>(
        "SELECT id, library_id, enabled, interval_minutes, next_run_at, last_run_at, \
                created_at, updated_at \
         FROM scan_schedules \
         WHERE enabled = 1 AND (next_run_at IS NULL OR next_run_at <= ?1)",
    )
    .bind(now)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Advance a schedule after a tick: last run + next window.
pub async fn mark_next_run(
    write_actor: &WriteActorHandle,
    id: ScanScheduleId,
    last_run_at: i64,
    next_run_at: i64,
) -> Result<(), ModelError> {
    write_actor
        .update(
            WritePriority::Low,
            TableName::ScanSchedules,
            vec!["last_run_at", "next_run_at", "updated_at"],
            vec![
                SqlValue::integer(last_run_at),
                SqlValue::integer(next_run_at),
                SqlValue::integer(next_run_at),
            ],
            vec!["id"],
            vec![SqlValue::text(id.to_string())],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}

/// Delete the schedule for a library. Idempotent.
pub async fn delete_by_library(
    write_actor: &WriteActorHandle,
    library_id: LibraryId,
) -> Result<(), ModelError> {
    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::GenericDelete {
            table: TableName::ScanSchedules,
            filter_columns: vec!["library_id"],
            filter_values: vec![SqlValue::text(library_id.to_string())],
            reply: tx,
        })
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    rx.await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}
