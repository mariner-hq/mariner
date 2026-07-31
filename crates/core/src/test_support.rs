//! Shared test helpers for model repository tests.
//!
//! Provides an in-memory SQLite pool with migrations applied,
//! so each model-file test module can get a ready-to-use pool
//! without duplicating the setup boilerplate.

use std::path::{Path, PathBuf};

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

/// Write an executable fake-`ffprobe` shell script into `dir` that runs
/// `body` when invoked. Lets tests exercise the full subprocess path
/// without a real ffprobe (which may not exist in CI).
///
/// Uses a `#!/bin/sh` shebang — Linux-only (matching the project's target
/// platform).
pub fn write_fake_ffprobe(dir: &Path, body: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;

    let path = dir.join("fake-ffprobe");
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).expect("write fake ffprobe");
    let mut perms = std::fs::metadata(&path)
        .expect("stat fake ffprobe")
        .permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(&path, perms).expect("chmod fake ffprobe");
    path
}
