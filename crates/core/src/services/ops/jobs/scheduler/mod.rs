//! Generic scheduled-task engine (recurrence only): one persisted, admin-visible
//! scheduler drives every periodic server task. The engine only schedules and
//! dispatches — an [`ExecutorRegistry`](crate::services::ops::jobs::ExecutorRegistry)
//! maps a task `kind` to the [`JobExecutor`](crate::services::ops::jobs::JobExecutor)
//! that owns the work. Tasks are `scheduled_tasks` rows; `task_runs` is history.
//!
//! Adding a built-in job touches only [`builtins`]: define a
//! [`Job`](crate::services::ops::jobs::Job) and add it to [`builtin_jobs`].

mod builtins;
mod engine;

#[cfg(test)]
mod tests;

pub use builtins::{
    JobDeps, ScanLibraryExecutor, builtin_jobs, marker_analysis_job, probe_concurrency, probe_job,
    probe_scan_job, trickplay_job,
};
pub use engine::{SchedulerService, next_run_after};
