//! Generic scheduled-task engine.
//!
//! One persisted, admin-visible scheduler drives every periodic server task.
//! The engine only schedules/dispatches: an [`ExecutorRegistry`] maps a task
//! `kind` to a [`JobExecutor`] that owns the actual work. Tasks are
//! `scheduled_tasks` rows; `task_runs` is run history.
//!
//! **Adding a built-in job touches only [`builtins`]:** define it as a [`Job`]
//! (metadata + handler in one value) and add it to [`builtin_jobs`]. The same
//! [`Job`] catalog is the shape a future background queue resolves against —
//! `JobContext::config` is the payload slot.

mod builtins;
mod engine;
mod job;
mod registry;

#[cfg(test)]
mod tests;

pub use builtins::{builtin_jobs, JobDeps, ScanLibraryExecutor};
pub use engine::{next_run_after, SchedulerService};
pub use job::{Job, JobContext, JobError, JobExecutor, JobKindInfo, JobOutcome};
pub use registry::ExecutorRegistry;
