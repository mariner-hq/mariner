//! The job abstraction: context, outcome, error, and the [`Job`] descriptor.
//!
//! A job is described **once** as a [`Job`] value (metadata + handler). Two
//! engines resolve work through the same catalog: the recurring scheduler and
//! the on-demand queue. [`JobContext`] therefore carries its run origin plus the
//! capabilities a handler may use — progress reporting and cancellation.
//! Scheduled runs receive inert values, so a handler never branches on which
//! engine is running it.

use super::cancel::CancelToken;
use super::policy::QueuePolicy;
use super::progress::ProgressReporter;
use crate::{JobId, ScheduledTaskId};
use futures_util::future::BoxFuture;
use mariner_db::models::scheduled_task::ScheduleSpec;
use std::sync::Arc;

/// Which engine is running this job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobOrigin {
    /// A recurring task run (its `scheduled_tasks` row).
    Scheduled(ScheduledTaskId),
    /// A one-off queued job.
    Queued(JobId),
}

/// Context handed to an executor for one run.
#[derive(Debug, Clone)]
pub struct JobContext {
    pub origin: JobOrigin,
    /// Nullable scope ref (e.g. a library id or media item id).
    pub subject: Option<String>,
    /// Opaque JSON payload (empty for scheduled runs; the queue fills it).
    pub config: serde_json::Value,
    pub now: i64,
    /// Progress cursor. A no-op for scheduled runs.
    pub progress: ProgressReporter,
    /// Cooperative stop signal. Never cancelled for scheduled runs.
    pub cancel: CancelToken,
}

impl JobContext {
    /// The queue job id, when this run came from the queue.
    pub fn job_id(&self) -> Option<&JobId> {
        match &self.origin {
            JobOrigin::Queued(id) => Some(id),
            JobOrigin::Scheduled(_) => None,
        }
    }

    /// The scheduled-task id, when this run came from the scheduler.
    pub fn task_id(&self) -> Option<&ScheduledTaskId> {
        match &self.origin {
            JobOrigin::Scheduled(id) => Some(id),
            JobOrigin::Queued(_) => None,
        }
    }

    /// Whether the run has been asked to stop.
    pub fn is_cancelled(&self) -> bool {
        self.cancel.is_cancelled()
    }
}

/// What a successful run reports (for the run history + logs).
#[derive(Debug, Clone, Default)]
pub struct JobOutcome {
    pub summary: Option<String>,
}

/// Discovery metadata for one registered task kind (the admin UI's dropdown).
#[derive(Debug, Clone)]
pub struct JobKindInfo {
    pub kind: &'static str,
    pub label: &'static str,
    pub requires_subject: bool,
    pub default_spec: Option<ScheduleSpec>,
    /// Whether the kind can be enqueued as a one-off job.
    pub queueable: bool,
    /// Per-kind in-flight limit when queueable.
    pub concurrency: Option<usize>,
    /// Per-kind dispatch priority when queueable.
    pub priority: Option<i64>,
}

/// An executor failure. The message is surfaced in the run history.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct JobError(pub String);

impl JobError {
    pub fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

/// The unit of work behind a task kind.
#[async_trait::async_trait]
pub trait JobExecutor: Send + Sync {
    /// Stable token stored in `scheduled_tasks.kind` / `jobs.kind`.
    fn kind(&self) -> &'static str;
    /// Human label for the admin UI.
    fn label(&self) -> &'static str;
    /// The schedule a seeded task of this kind uses (globals only).
    fn default_spec(&self) -> Option<ScheduleSpec> {
        None
    }
    /// Whether the task must carry a `subject`.
    fn requires_subject(&self) -> bool {
        false
    }
    /// How the on-demand queue runs this kind. `None` = schedule-only.
    fn queue_policy(&self) -> Option<QueuePolicy> {
        None
    }
    async fn run(&self, ctx: JobContext) -> Result<JobOutcome, JobError>;
}

type Handler = dyn Fn(JobContext) -> BoxFuture<'static, Result<JobOutcome, JobError>> + Send + Sync;

/// A declarative job definition: metadata + handler in one value.
///
/// Build it fluently and finish with [`Job::executor`]:
///
/// ```ignore
/// Job::new("session_cleanup", "Expired session cleanup")
///     .interval(3600)
///     .on(move |_| { let auth = auth.clone(); async move {
///         let n = auth.cleanup_expired().await.map_err(|e| JobError::new(e.to_string()))?;
///         Ok(JobOutcome { summary: Some(format!("removed {n} sessions")) })
///     }})
///     .executor()
/// ```
#[derive(Clone)]
pub struct Job {
    kind: &'static str,
    label: &'static str,
    requires_subject: bool,
    default_spec: Option<ScheduleSpec>,
    queue: Option<QueuePolicy>,
    handler: Option<Arc<Handler>>,
}

impl Job {
    pub fn new(kind: &'static str, label: &'static str) -> Self {
        Self {
            kind,
            label,
            requires_subject: false,
            default_spec: None,
            queue: None,
            handler: None,
        }
    }

    /// Require a `subject` (e.g. a library id).
    pub fn subject(mut self) -> Self {
        self.requires_subject = true;
        self
    }

    /// Default schedule for a seeded task: every `seconds`.
    pub fn interval(mut self, seconds: u64) -> Self {
        self.default_spec = Some(ScheduleSpec::Interval { seconds });
        self
    }

    /// Default schedule for a seeded task: daily at `hour:minute` UTC.
    pub fn daily(mut self, hour: u8, minute: u8) -> Self {
        self.default_spec = Some(ScheduleSpec::Daily { hour, minute });
        self
    }

    /// Default schedule for a seeded task: weekly (Monday = 0 … Sunday = 6).
    pub fn weekly(mut self, weekday: u8, hour: u8, minute: u8) -> Self {
        self.default_spec = Some(ScheduleSpec::Weekly {
            weekday,
            hour,
            minute,
        });
        self
    }

    /// Make this kind enqueueable as a one-off job with `policy`.
    pub fn queue(mut self, policy: QueuePolicy) -> Self {
        self.queue = Some(policy);
        self
    }

    /// The job body. The closure takes a [`JobContext`] and returns a future.
    pub fn on<F, Fut>(mut self, f: F) -> Self
    where
        F: Fn(JobContext) -> Fut + Send + Sync + 'static,
        Fut: std::future::Future<Output = Result<JobOutcome, JobError>> + Send + 'static,
    {
        self.handler = Some(Arc::new(move |ctx| Box::pin(f(ctx))));
        self
    }

    /// Finish the definition for registration.
    pub fn executor(self) -> Arc<dyn JobExecutor> {
        Arc::new(self)
    }
}

#[async_trait::async_trait]
impl JobExecutor for Job {
    fn kind(&self) -> &'static str {
        self.kind
    }

    fn label(&self) -> &'static str {
        self.label
    }

    fn default_spec(&self) -> Option<ScheduleSpec> {
        self.default_spec.clone()
    }

    fn requires_subject(&self) -> bool {
        self.requires_subject
    }

    fn queue_policy(&self) -> Option<QueuePolicy> {
        self.queue
    }

    async fn run(&self, ctx: JobContext) -> Result<JobOutcome, JobError> {
        match &self.handler {
            Some(handler) => handler(ctx).await,
            // A `Job` registered without `.on()` is a bug, not a no-op — surface
            // it in the run history instead of silently "succeeding".
            None => Err(JobError::new(format!(
                "job '{}' has no handler registered",
                self.kind
            ))),
        }
    }
}
