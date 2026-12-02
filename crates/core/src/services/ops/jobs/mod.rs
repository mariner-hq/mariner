//! Background job subsystem.
//!
//! One job catalog (`Job` + [`ExecutorRegistry`]) serves two engines:
//!
//! - [`scheduler`](scheduler) — recurring `scheduled_tasks` rows, single-flight,
//!   run history. No progress, no cancellation (runs end by returning).
//! - [`queue`](queue) — one-off `jobs` rows enqueued on demand: durable status,
//!   priority, progress, cancellation, retries and boot recovery.
//!
//! Adding a job touches only [`scheduler::builtins`]: define it as a [`Job`]
//! (metadata + handler) and, if it can also run on demand, give it a
//! [`QueuePolicy`](policy::QueuePolicy) with `.queue(...)`.

pub mod cancel;
pub mod descriptor;
pub mod policy;
pub mod progress;
pub mod queue;
pub mod registry;
pub mod scheduler;

/// Priority override for on-demand work for the media item a viewer is
/// watching right now. The queue's politeness gate may run this job during
/// playback while deferring the same kind's background work.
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

/// Start a real queue for a service test. The dispatcher runs, so an enqueue
/// really executes the registered handler.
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
