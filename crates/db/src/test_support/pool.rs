use super::*;

/// Create an in-memory SQLite database with all migrations applied.
///
/// For tests that don't yet use the WriteActor. When the test's service is
/// migrated to the actor, switch to [`test_db`].
pub async fn test_pool() -> SqlitePool {
    let pool = SqlitePool::connect(":memory:")
        .await
        .expect("failed to create in-memory SQLite pool");

    sqlx::migrate!("../../migrations")
        .run(&pool)
        .await
        .expect("failed to run migrations on test pool");

    pool
}

// ---------------------------------------------------------------------------
// TestDb — canonical actor-aware test database
// ---------------------------------------------------------------------------

/// A test database that owns a file-backed pool, a spawned WriteActor on the
/// same file, and the [`TempDir`] that keeps everything alive.
///
/// `TestDb` is dropped at the end of the test — the directory, pool, and
/// actor are all cleaned up automatically.
///
/// `SqlitePool` is `Arc`-backed — `db.pool.clone` is cheap.
#[cfg(any(test, feature = "test-utils"))]
pub struct TestDb {
    pub pool: SqlitePool,
    pub handle: crate::write_actor::WriteActorHandle,
    /// The spawned write-actor task, awaited by [`TestDb::shutdown`].
    actor: Option<tokio::task::JoinHandle<()>>,
    _dir: tempfile::TempDir,
}

/// Canonical actor-aware test database: file-backed pool + WriteActor on the
/// **same** database, migrations applied, actor spawned.
///
/// Every test of an actor-backed service calls this. For tests of services
/// not yet migrated, use [`test_pool`] and switch to `test_db` on migration.
///
/// ```ignore
/// let db = test_support::test_db().await;
/// let pool = db.pool.clone(); // cheap Arc clone
/// // db.handle for the WriteActor
/// ```
#[cfg(any(test, feature = "test-utils"))]
pub async fn test_db() -> TestDb {
    let dir = tempfile::tempdir().expect("temp dir for test database");
    let db_path = dir.path().join("test.db");

    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(4)
        .connect_with(
            sqlx::sqlite::SqliteConnectOptions::new()
                .filename(&db_path)
                .create_if_missing(true)
                .pragma("journal_mode", "WAL")
                .pragma("synchronous", "NORMAL")
                .busy_timeout(std::time::Duration::from_secs(5)),
        )
        .await
        .expect("failed to create file-backed SQLite pool");

    sqlx::migrate!("../../migrations")
        .run(&pool)
        .await
        .expect("failed to run migrations on test database");

    let (actor, handle) = crate::write_actor::WriteActor::new(&db_path)
        .await
        .expect("WriteActor");
    let actor = actor.spawn();

    TestDb {
        pool,
        handle,
        actor: Some(actor),
        _dir: dir,
    }
}

impl TestDb {
    /// The on-disk path of the test database file (for snapshot/restore tests).
    pub fn db_path(&self) -> std::path::PathBuf {
        self._dir.path().join("test.db")
    }

    /// Stop the write actor and close the read pool, then wait for the actor
    /// task to exit. This is the test-side equivalent of a server shutdown:
    /// no connection holds the database files afterwards, so a restore drill
    /// can delete and replace them exactly as the next boot would.
    pub async fn shutdown(&mut self) {
        self.handle.shutdown();
        self.pool.close().await;
        if let Some(actor) = self.actor.take() {
            let _ = actor.await;
        }
    }
}

/// File-backed pool without an actor — only for tests that need the
/// `TempDir` and pool separately (currently just `scan.rs`).
/// Prefer [`test_db`] for new tests.
#[doc(hidden)]
pub async fn test_pool_file() -> (SqlitePool, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("temp dir for file-backed test db");
    let db_path = dir.path().join("test.db");
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(4)
        .connect_with(
            sqlx::sqlite::SqliteConnectOptions::new()
                .filename(db_path)
                .create_if_missing(true)
                .pragma("journal_mode", "WAL"),
        )
        .await
        .expect("failed to create file-backed SQLite pool");

    sqlx::migrate!("../../migrations")
        .run(&pool)
        .await
        .expect("failed to run migrations on test pool");

    (pool, dir)
}
