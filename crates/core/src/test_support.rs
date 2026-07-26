//! Shared test helpers for model repository tests.
//!
//! Provides an in-memory SQLite pool with migrations applied,
//! so each model-file test module can get a ready-to-use pool
//! without duplicating the setup boilerplate.

use sqlx::SqlitePool;

/// Create an in-memory SQLite database with all migrations applied.
///
/// Call this at the start of every test that needs a real database.
/// The pool is destroyed when it goes out of scope (no cleanup needed).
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

/// Return the current Unix time in seconds.
///
/// In tests this is infallible — `SystemTime::now` always returns a time
/// after `UNIX_EPOCH` on any modern host.
pub fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}
