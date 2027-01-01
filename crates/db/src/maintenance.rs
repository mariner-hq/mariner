//! Periodic database maintenance.

use crate::models::error::ModelError;
use crate::write_actor::{WriteActorHandle, WriteCommand};
use sqlx::{Connection, SqliteConnection, SqlitePool, sqlite::SqliteConnectOptions};
use std::path::Path;
use tokio::sync::oneshot;

#[derive(Debug, thiserror::Error)]
pub enum RestoreCheckError {
    #[error("database file missing or empty")]
    Missing,
    #[error("database path is not a regular file")]
    NotFile,
    #[error("cannot inspect database file: {0}")]
    Metadata(std::io::Error),
    #[error("cannot run isolated database check: {0}")]
    Runtime(std::io::Error),
    #[error("SQLite restore check failed: {0}")]
    Sqlite(#[from] sqlx::Error),
    #[error("required Mariner schema missing")]
    Schema,
    #[error("SQLite integrity check failed: {0}")]
    Integrity(String),
    #[error("WAL checkpoint incomplete: {0:?}")]
    Checkpoint((i64, i64, i64)),
}

enum Operation {
    Identity,
    Snapshot,
    Checkpoint,
}

/// Boot runs its own integrity check; snapshots need one before replacement.
pub fn check_mariner_schema(path: &Path) -> Result<(), RestoreCheckError> {
    isolated_check(path, Operation::Identity)
}

pub fn check_snapshot(path: &Path) -> Result<(), RestoreCheckError> {
    isolated_check(path, Operation::Snapshot)
}

pub fn checkpoint_before_restore(path: &Path) -> Result<(), RestoreCheckError> {
    isolated_check(path, Operation::Checkpoint)
}

/// Restore runs synchronously before pool creation and in blocking workers.
/// Isolate the executor from any ambient runtime, and join before file swaps.
fn isolated_check(path: &Path, operation: Operation) -> Result<(), RestoreCheckError> {
    let meta = std::fs::metadata(path).map_err(|error| match error.kind() {
        std::io::ErrorKind::NotFound => RestoreCheckError::Missing,
        _ => RestoreCheckError::Metadata(error),
    })?;
    if !meta.is_file() {
        return Err(RestoreCheckError::NotFile);
    }
    if meta.len() == 0 && !matches!(operation, Operation::Checkpoint) {
        return Err(RestoreCheckError::Missing);
    }
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .spawn_scoped(scope, || {
                tokio::runtime::Builder::new_current_thread()
                    .build()
                    .map_err(RestoreCheckError::Runtime)?
                    .block_on(async {
                        let options = SqliteConnectOptions::new()
                            .filename(path)
                            .create_if_missing(false)
                            .read_only(!matches!(operation, Operation::Checkpoint));
                        let mut conn = SqliteConnection::connect_with(&options).await?;
                        let result = check(&mut conn, operation).await;
                        conn.close().await?;
                        result
                    })
            })
            .map_err(RestoreCheckError::Runtime)?
            .join()
            .map_err(|_| {
                RestoreCheckError::Runtime(std::io::Error::other("restore check thread panicked"))
            })?
    })
}

// PRAGMA result columns depend on SQLite's runtime state and have no stable
// declared types for offline inference. Decode their positional results here.
const CHECKPOINT: &str = "PRAGMA wal_checkpoint(TRUNCATE)";
const QUICK_CHECK: &str = "PRAGMA quick_check";

async fn check(conn: &mut SqliteConnection, operation: Operation) -> Result<(), RestoreCheckError> {
    if matches!(operation, Operation::Checkpoint) {
        let status = sqlx::query_as(CHECKPOINT).fetch_one(conn).await?;
        if !completed(status) {
            return Err(RestoreCheckError::Checkpoint(status));
        }
        return Ok(());
    }
    let tables = sqlx::query_scalar!(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name IN ('users', '_sqlx_migrations')"
    )
    .fetch_one(&mut *conn)
    .await?;
    if tables != 2 {
        return Err(RestoreCheckError::Schema);
    }
    if matches!(operation, Operation::Snapshot) {
        let result: String = sqlx::query_scalar(QUICK_CHECK).fetch_one(conn).await?;
        if result != "ok" {
            return Err(RestoreCheckError::Integrity(result));
        }
    }
    Ok(())
}

fn completed((busy, log, checkpointed): (i64, i64, i64)) -> bool {
    busy == 0 && checkpointed >= log
}

/// A cheap liveness probe used by readiness checks.
pub async fn ping(pool: &SqlitePool) -> Result<(), ModelError> {
    sqlx::query_scalar!("SELECT 1")
        .fetch_one(pool)
        .await
        .map_err(ModelError::from)?;
    Ok(())
}

/// Called once at startup before serving; a non-`ok` result means the database
/// is not safe to serve.
pub async fn quick_check(pool: &SqlitePool) -> Result<(), ModelError> {
    let row: (String,) = sqlx::query_as(QUICK_CHECK)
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
        let (busy, log, checkpointed): (i64, i64, i64) = sqlx::query_as(CHECKPOINT)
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

    #[test]
    fn restore_checks_never_bootstrap_a_missing_or_foreign_database() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("live.db");
        assert!(matches!(
            checkpoint_before_restore(&db),
            Err(RestoreCheckError::Missing)
        ));
        assert!(!db.exists());
        assert!(matches!(
            check_snapshot(dir.path()),
            Err(RestoreCheckError::NotFile)
        ));
        std::fs::write(&db, b"not sqlite").unwrap();
        assert!(matches!(
            check_snapshot(&db),
            Err(RestoreCheckError::Sqlite(_))
        ));
        assert_eq!(std::fs::read(&db).unwrap(), b"not sqlite");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[tokio::test]
    async fn restore_distinguishes_foreign_schema_and_corruption() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("foreign.db");
        let options = SqliteConnectOptions::new()
            .filename(&path)
            .create_if_missing(true);
        let mut db = SqliteConnection::connect_with(&options).await.unwrap();
        sqlx::query("CREATE TABLE unrelated (id INTEGER)")
            .execute(&mut db)
            .await
            .unwrap();
        db.close().await.unwrap();
        let before = std::fs::read(&path).unwrap();
        assert!(matches!(
            check_snapshot(&path),
            Err(RestoreCheckError::Schema)
        ));
        assert_eq!(std::fs::read(&path).unwrap(), before);
        #[cfg(unix)]
        {
            let loop_path = dir.path().join("cycle");
            std::os::unix::fs::symlink(&loop_path, &loop_path).unwrap();
            assert!(matches!(
                check_mariner_schema(&loop_path),
                Err(RestoreCheckError::Metadata(_))
            ));
        }
    }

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
