#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Test facade — the single `test-utils` surface for dependent crates.
//!
//! Re-exports the db crate's seed factories and in-memory migrated pool
//!  plus the media subprocess fixtures, so `api` and the
//! binary keep a dev-dependency on `mariner-core` alone.

pub use mariner_db::test_support::*;
pub use mariner_media::test_support::write_fake_ffprobe;

use crate::services::{
    ExecutorRegistry, Job, JobExecutor, JobOutcome, QueueConfig, QueuePolicy, QueueService,
};
use std::sync::Arc;

/// Start a real queue over `jobs` for an integration-style test.
pub async fn start_test_queue(
    db: &crate::test_support::TestDb,
    jobs: Vec<Arc<dyn JobExecutor>>,
) -> QueueService {
    let queue = QueueService::new(db.pool.clone(), ExecutorRegistry::from_jobs(jobs))
        .with_write_actor(db.handle.clone())
        .with_config(QueueConfig {
            max_concurrent: 8,
            retry_base_seconds: 0,
        });
    queue.start().await.expect("test queue starts");
    queue
}

/// Start a queue with stand-in executors for `kinds` (admission tests in
/// dependent crates that only assert the hand-off, not the work).
pub async fn start_test_queue_with_kinds(
    db: &crate::test_support::TestDb,
    kinds: &[&'static str],
) -> QueueService {
    let jobs: Vec<Arc<dyn JobExecutor>> = kinds
        .iter()
        .map(|kind| {
            Job::new(kind, "Test job")
                .queue(QueuePolicy::new())
                .on(|_ctx| async { Ok(JobOutcome::default()) })
                .executor()
        })
        .collect();
    start_test_queue(db, jobs).await
}
