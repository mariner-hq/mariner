use super::*;

/// An in-memory database with all migrations applied, for tests that don't use
/// the WriteActor yet; switch to [`test_db`] once the service is migrated.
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

/// A test database that owns a file-backed pool, a spawned WriteActor on the
/// same file, and the [`TempDir`] keeping both alive.
///
/// Dropping `TestDb` cleans up the directory, pool and actor. `SqlitePool` is
/// `Arc`-backed, so `db.pool.clone()` is cheap.
#[cfg(any(test, feature = "test-utils"))]
pub struct TestDb {
    pub pool: SqlitePool,
    pub handle: crate::write_actor::WriteActorHandle,
    /// The spawned write-actor task.
    actor: Option<tokio::task::JoinHandle<()>>,
    _dir: tempfile::TempDir,
}

/// The canonical actor-backed test database: migrations applied, actor spawned.
/// Tests of a not-yet-migrated service still use [`test_pool`].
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
    /// The on-disk path of the database file (for snapshot/restore tests).
    pub fn db_path(&self) -> std::path::PathBuf {
        self._dir.path().join("test.db")
    }

    /// The test-side equivalent of a server shutdown: after this no connection
    /// holds the files, so a restore drill can replace them as the next boot would.
    pub async fn shutdown(&mut self) {
        self.handle.shutdown();
        self.pool.close().await;
        if let Some(actor) = self.actor.take() {
            let _ = actor.await;
        }
    }
}

/// File-backed pool without an actor, for tests that need the pool and
/// `TempDir` separately; prefer [`test_db`].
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
