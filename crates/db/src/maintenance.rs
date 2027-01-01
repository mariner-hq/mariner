//! Periodic database maintenance.

use crate::models::error::ModelError;
use crate::write_actor::{WriteActorHandle, WriteCommand};
use sqlx::SqlitePool;
use tokio::sync::oneshot;

/// Check installation identity before the bootstrap pool can create tables.
/// Boot runs its own integrity check; snapshots need one before replacement.
pub fn has_mariner_schema(path: &std::path::Path) -> bool {
    open_mariner_database(path).is_some()
}

pub fn valid_snapshot(path: &std::path::Path) -> bool {
    open_mariner_database(path).is_some_and(|conn| {
        matches!(conn.query_row("PRAGMA quick_check", [], |row| row.get::<_, String>(0)),
            Ok(result) if result == "ok")
    })
}

fn open_mariner_database(path: &std::path::Path) -> Option<rusqlite::Connection> {
    if !std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() > 0) {
        return None;
    }
    let conn =
        rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .ok()?;
    let tables: i64 = conn.query_row(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name IN ('users', '_sqlx_migrations')",
        [], |row| row.get(0),
    ).ok()?;
    (tables == 2).then_some(conn)
}

fn completed((busy, log, checkpointed): (i64, i64, i64)) -> bool {
    busy == 0 && checkpointed >= log
}

/// Boot-only checkpoint. Never create or migrate a missing database, and
/// close the last connection before the caller swaps the file.
pub fn checkpoint_before_restore(path: &std::path::Path) -> Result<(), ModelError> {
    let database_error = |e: rusqlite::Error| ModelError::DatabaseError(e.to_string());
    let conn =
        rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)
            .map_err(database_error)?;
    let status = conn
        .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .map_err(database_error)?;
    conn.close().map_err(|(_, e)| database_error(e))?;
    if !completed(status) {
        return Err(ModelError::DatabaseError(format!(
            "WAL checkpoint incomplete: {status:?}"
        )));
    }
    Ok(())
}

/// A cheap liveness probe used by readiness checks.
pub async fn ping(pool: &SqlitePool) -> Result<(), ModelError> {
    sqlx::query("SELECT 1")
        .execute(pool)
        .await
        .map_err(ModelError::from)?;
    Ok(())
}

/// Called once at startup before serving; a non-`ok` result means the database
/// is not safe to serve.
pub async fn quick_check(pool: &SqlitePool) -> Result<(), ModelError> {
    let row: (String,) = sqlx::query_as("PRAGMA quick_check")
        .fetch_one(pool)
        .await
        .map_err(ModelError::from)?;
    if row.0 != "ok" {
        return Err(ModelError::DatabaseError(format!(
            "sqlite quick_check failed: {}",
            row.0
        )));
    }
    Ok(())
}

/// Called during graceful shutdown after the job queue has drained, so the next
/// boot starts from a compact WAL. A busy/incomplete checkpoint is an error even
/// though SQLite returned no SQL error.
pub async fn checkpoint_wal(pool: &SqlitePool) -> Result<(), ModelError> {
    // A just-stopped writer connection/Long-lived reader may release its WAL
    // lock a fraction after the task join; retry briefly instead of reporting a
    // false incomplete checkpoint.
    let mut last = String::new();
    for attempt in 0..20 {
        let (busy, log, checkpointed): (i64, i64, i64) =
            sqlx::query_as("PRAGMA wal_checkpoint(TRUNCATE)")
                .fetch_one(pool)
                .await
                .map_err(ModelError::from)?;
        if completed((busy, log, checkpointed)) {
            return Ok(());
        }
        last = format!("busy={busy}, log={log}, checkpointed={checkpointed}");
        if attempt < 19 {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    }
    Err(ModelError::DatabaseError(format!(
        "WAL checkpoint incomplete ({last})"
    )))
}

/// Refresh SQLite query-planner statistics through the single writer.
pub async fn optimize(write_actor: &WriteActorHandle) -> Result<(), ModelError> {
    let (tx, rx) = oneshot::channel();
    write_actor
        .send_low(WriteCommand::OptimizeDatabase { reply: tx })
        .await
        .map_err(ModelError::from)?;
    rx.await
        .map_err(|_| ModelError::WriteUnavailable("write actor stopped".to_string()))?
        .map_err(ModelError::from)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::test_db;

    #[tokio::test]
    async fn integrity_checks_run_against_a_fresh_database() {
        let db = test_db().await;
        ping(&db.pool).await.expect("ping");
        quick_check(&db.pool).await.expect("quick_check");
        checkpoint_wal(&db.pool).await.expect("checkpoint");
    }

    #[tokio::test]
    async fn optimize_runs_against_a_fresh_database() {
        let db = test_db().await;
        optimize(&db.handle).await.expect("optimize");
    }
}
