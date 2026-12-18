//! Periodic database maintenance.

use crate::models::error::ModelError;
use crate::write_actor::{WriteActorHandle, WriteCommand};
use sqlx::SqlitePool;
use tokio::sync::oneshot;

/// A cheap liveness probe used by readiness checks.
pub async fn ping(pool: &SqlitePool) -> Result<(), ModelError> {
    sqlx::query("SELECT 1")
        .execute(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}

/// Called once at startup before serving; a non-`ok` result means the database
/// is not safe to serve.
pub async fn quick_check(pool: &SqlitePool) -> Result<(), ModelError> {
    let row: (String,) = sqlx::query_as("PRAGMA quick_check")
        .fetch_one(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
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
                .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
        if busy == 0 && checkpointed >= log {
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
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    rx.await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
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
