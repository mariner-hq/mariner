//! Generic scheduled-task engine (recurrence only).
//!
//! One persisted, admin-visible scheduler drives every periodic server task.
//! The engine only schedules/dispatches: an
//! [`ExecutorRegistry`](crate::services::ops::jobs::ExecutorRegistry) maps a
//! task `kind` to a [`JobExecutor`](crate::services::ops::jobs::JobExecutor)
//! that owns the actual work. Tasks are `scheduled_tasks` rows; `task_runs` is
//! run history.
//!
//! **Adding a built-in job touches only [`builtins`]:** define it as a
//! [`Job`](crate::services::ops::jobs::Job) (metadata + handler in one value)
//! and add it to [`builtin_jobs`].

mod builtins;
mod engine;

#[cfg(test)]
mod tests;

pub use builtins::{
    builtin_jobs, marker_analysis_job, probe_job, trickplay_job, JobDeps, ScanLibraryExecutor,
};
pub use engine::{next_run_after, SchedulerService};
