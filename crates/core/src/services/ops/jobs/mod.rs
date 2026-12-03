//! One job catalog (`Job` + [`ExecutorRegistry`]) serves two engines:
//! [`scheduler`](scheduler) for recurring single-flight runs, and
//! [`queue`](queue) for durable on-demand jobs with progress, cancellation and
//! retries.
//!
//! Adding a job means defining it in [`scheduler::builtins`] and, if it can
//! also run on demand, giving it a [`QueuePolicy`](policy::QueuePolicy).

pub mod cancel;
pub mod descriptor;
pub mod policy;
pub mod progress;
pub mod queue;
pub mod registry;
pub mod scheduler;

/// Priority for work on the item a viewer is watching now: the politeness gate
/// may run it during playback while deferring same-kind background work.
pub const WATCHED_PRIORITY: i64 = 1_000;

pub use cancel::CancelToken;
pub use descriptor::{Job, JobContext, JobError, JobExecutor, JobKindInfo, JobOrigin, JobOutcome};
pub use policy::{QueuePolicy, RecoverPolicy};
pub use progress::{JobProgressUpdate, ProgressReporter, ProgressSink};
pub use queue::{
    EnqueueOutcome, EnqueueRequest, QueueConfig, QueueError, QueueRecoveryReport, QueueService,
    QueueSummary,
};
pub use registry::ExecutorRegistry;

/// The dispatcher runs, so an enqueue really executes the registered handler.
#[cfg(test)]
pub(crate) async fn start_test_queue(
    jobs: Vec<std::sync::Arc<dyn JobExecutor>>,
    db: &crate::test_support::TestDb,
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
