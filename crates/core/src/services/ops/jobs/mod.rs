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

pub use cancel::CancelToken;
pub use descriptor::{Job, JobContext, JobError, JobExecutor, JobKindInfo, JobOrigin, JobOutcome};
pub use policy::{QueuePolicy, RecoverPolicy};
pub use progress::{JobProgressUpdate, ProgressReporter, ProgressSink};
pub use queue::{
    EnqueueOutcome, EnqueueRequest, QueueConfig, QueueError, QueueService, QueueSummary,
};
pub use registry::ExecutorRegistry;
