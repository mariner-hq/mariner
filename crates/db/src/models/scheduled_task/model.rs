//! Scheduled-task model (MAR-067).

use crate::{ScheduledTaskId, TaskRunId};

/// A typed recurrence (ADR-024). Stored as JSON in `scheduled_tasks.schedule`.
/// Daily/Weekly are evaluated in UTC; a per-installation timezone policy is a
/// separate later decision.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ScheduleSpec {
    Interval { seconds: u64 },
    Daily { hour: u8, minute: u8 },
    Weekly { weekday: u8, hour: u8, minute: u8 },
}

/// One scheduled background task.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct ScheduledTask {
    pub id: ScheduledTaskId,
    pub kind: String,
    /// Nullable scope ref (e.g. a library id); `None` = global.
    pub subject: Option<String>,
    /// JSON params beyond the subject.
    pub config: String,
    /// JSON `ScheduleSpec`.
    pub schedule: String,
    pub enabled: bool,
    pub next_run_at: Option<i64>,
    pub last_run_at: Option<i64>,
    pub last_status: Option<String>,
    pub last_error: Option<String>,
    pub last_duration_ms: Option<i64>,
    pub consecutive_failures: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Fields for the first insert of a scheduled task.
#[derive(Debug, Clone)]
pub struct NewScheduledTask {
    pub id: ScheduledTaskId,
    pub kind: String,
    pub subject: Option<String>,
    pub config: String,
    pub schedule: String,
    pub enabled: bool,
    pub next_run_at: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// One execution of a scheduled task.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct TaskRun {
    pub id: TaskRunId,
    pub task_id: ScheduledTaskId,
    pub started_at: i64,
    pub finished_at: Option<i64>,
    pub status: String,
    pub summary: Option<String>,
    pub error: Option<String>,
}

/// Fields for recording one run.
#[derive(Debug, Clone)]
pub struct NewTaskRun {
    pub id: TaskRunId,
    pub task_id: ScheduledTaskId,
    pub started_at: i64,
    pub finished_at: i64,
    pub status: String,
    pub summary: Option<String>,
    pub error: Option<String>,
}
