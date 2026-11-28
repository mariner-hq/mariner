//! The scheduling engine: schedule math, CRUD, and the 60 s tick that
//! dispatches due tasks to their [`super::JobExecutor`]. Owns the single-flight
//! guard and run-history retention; never owns domain logic.

use crate::services::ops::jobs::{
    CancelToken, ExecutorRegistry, JobContext, JobKindInfo, JobOrigin, ProgressReporter,
};
use crate::services::ServiceError;
use crate::util;
use crate::{LibraryId, ScheduledTaskId, TaskRunId};
use mariner_db::models::scheduled_task::{
    self, NewScheduledTask, NewTaskRun, RunOutcome, ScheduleSpec, ScheduledTask,
};
use mariner_db::write_actor::WriteActorHandle;
use sqlx::SqlitePool;
use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use tokio::sync::Semaphore;

/// Failed runs on a window before it advances anyway, so a permanently-broken
/// task stops retrying every tick.
const MAX_CONSECUTIVE_FAILURES: i64 = 3;

/// Background jobs allowed to run at once. Each job may take a read connection,
/// so this bounds their combined pool pressure and leaves room for requests.
const MAX_CONCURRENT_DISPATCH: usize = 2;

/// Run-history retention per task.
const MAX_RUNS_PER_TASK: i64 = 50;

/// The next run instant (UTC) strictly after `now` for a schedule spec.
pub fn next_run_after(spec: &ScheduleSpec, now: i64) -> i64 {
    match spec {
        ScheduleSpec::Interval { seconds } => {
            let seconds = i64::try_from(*seconds).unwrap_or(i64::MAX / 2).max(1);
            now.saturating_add(seconds)
        }
        ScheduleSpec::Daily { hour, minute } => next_daily(now, *hour, *minute, None),
        ScheduleSpec::Weekly {
            weekday,
            hour,
            minute,
        } => next_daily(now, *hour, *minute, Some(*weekday)),
    }
}

/// Next occurrence of a UTC `hour:minute`, optionally on a weekday
/// (Monday = 0 … Sunday = 6). Evaluated in UTC — a timezone policy is a later
/// decision.
pub(super) fn next_daily(now: i64, hour: u8, minute: u8, weekday: Option<u8>) -> i64 {
    let target = (hour.min(23) as i64) * 3600 + (minute.min(59) as i64) * 60;
    let day = now.div_euclid(86_400);
    let secs = now.rem_euclid(86_400);
    match weekday {
        None => {
            if secs < target {
                day * 86_400 + target
            } else {
                (day + 1) * 86_400 + target
            }
        }
        Some(target_weekday) => {
            // 1970-01-01 was a Thursday; with Monday = 0 that is index 3.
            let current = (day + 3).rem_euclid(7);
            let delta = (target_weekday.min(6) as i64 - current).rem_euclid(7);
            let mut candidate = (day + delta) * 86_400 + target;
            if candidate <= now {
                candidate += 7 * 86_400;
            }
            candidate
        }
    }
}

/// Reject schedules that would spin the engine or are out of range: any task
/// below 60 s, a scan below the 15-minute floor the per-library path also
/// enforces, and an out-of-range clock value (so the API 422s instead of
/// silently clamping).
pub(super) fn validate_schedule(kind: &str, spec: &ScheduleSpec) -> Result<(), ServiceError> {
    match spec {
        ScheduleSpec::Interval { seconds } => {
            let seconds = i64::try_from(*seconds).unwrap_or(i64::MAX);
            if seconds < 60 {
                return Err(ServiceError::InvalidInput(
                    "interval must be at least 60 seconds".to_owned(),
                ));
            }
            if kind == "scan" && seconds < crate::services::schedule::MIN_INTERVAL_MINUTES * 60 {
                return Err(ServiceError::InvalidInput(
                    "scan interval must be at least 15 minutes".to_owned(),
                ));
            }
        }
        ScheduleSpec::Daily { hour, minute } => {
            if *hour > 23 || *minute > 59 {
                return Err(ServiceError::InvalidInput(
                    "hour must be 0–23 and minute 0–59".to_owned(),
                ));
            }
        }
        ScheduleSpec::Weekly {
            weekday,
            hour,
            minute,
        } => {
            if *weekday > 6 || *hour > 23 || *minute > 59 {
                return Err(ServiceError::InvalidInput(
                    "weekday must be 0–6, hour 0–23, minute 0–59".to_owned(),
                ));
            }
        }
    }
    Ok(())
}

/// Schedules and dispatches tasks; never owns domain logic.
#[derive(Clone)]
pub struct SchedulerService {
    pool: SqlitePool,
    write_actor: Option<WriteActorHandle>,
    registry: ExecutorRegistry,
    events: Option<crate::events::EventBus>,
    running: Arc<Mutex<HashSet<ScheduledTaskId>>>,
    dispatch_slots: Arc<Semaphore>,
    /// Set after the queue exists (the queue needs the registry this service
    /// also owns): `run_now` enqueues queueable kinds through it.
    queue: Option<Arc<tokio::sync::OnceCell<crate::services::QueueService>>>,
}

impl SchedulerService {
    pub fn new(pool: SqlitePool, registry: ExecutorRegistry) -> Self {
        Self {
            pool,
            write_actor: None,
            registry,
            events: None,
            running: Arc::new(Mutex::new(HashSet::new())),
            dispatch_slots: Arc::new(Semaphore::new(MAX_CONCURRENT_DISPATCH)),
            queue: None,
        }
    }

    /// Attach the lazily-initialised queue handle (wired from `main.rs`).
    pub fn with_queue(
        mut self,
        queue: Arc<tokio::sync::OnceCell<crate::services::QueueService>>,
    ) -> Self {
        self.queue = Some(queue);
        self
    }

    pub fn with_write_actor(mut self, handle: WriteActorHandle) -> Self {
        self.write_actor = Some(handle);
        self
    }

    /// Override how many scheduler jobs may run at once.
    ///
    /// Clamped to `1..=8`: below 1 would deadlock dispatch, and above 8 has no
    /// benefit under the four-connection read budget.
    pub fn with_max_concurrent_jobs(mut self, max: usize) -> Self {
        self.dispatch_slots = Arc::new(Semaphore::new(max.clamp(1, 8)));
        self
    }

    /// Attach the event bus so task edits reach SSE/webhook consumers.
    pub fn with_events(mut self, events: crate::events::EventBus) -> Self {
        self.events = Some(events);
        self
    }

    /// `scheduled_task.updated` on every edit, plus `scan_schedule.updated` for
    /// scan tasks (the per-library view's event).
    async fn publish_updated(&self, task: &ScheduledTask) {
        let Some(bus) = &self.events else {
            return;
        };
        bus.publish(&crate::events::ScheduledTaskUpdated {
            task_id: task.id.to_string(),
        })
        .await;
        if task.kind == crate::services::schedule::SCAN_KIND {
            if let Some(library_id) = &task.subject {
                bus.publish(&crate::events::ScanScheduleUpdated {
                    library_id: library_id.clone(),
                })
                .await;
            }
        }
    }

    fn wa(&self) -> Result<&WriteActorHandle, ServiceError> {
        self.write_actor
            .as_ref()
            .ok_or(ServiceError::WriteActorNotConfigured)
    }

    /// Every task.
    pub async fn list(&self) -> Result<Vec<ScheduledTask>, ServiceError> {
        Ok(scheduled_task::list(&self.pool).await?)
    }

    /// Idempotently create a task for every subject-less executor that declares
    /// a default schedule.
    pub async fn ensure_seeded(&self) -> Result<(), ServiceError> {
        let now = util::now_secs()?;
        for executor in self.registry.iter() {
            let Some(spec) = executor.default_spec() else {
                continue;
            };
            if executor.requires_subject() {
                continue;
            }
            if scheduled_task::find_by_kind_subject(&self.pool, executor.kind(), None)
                .await?
                .is_some()
            {
                continue;
            }
            let schedule = serde_json::to_string(&spec)
                .map_err(|e| ServiceError::InvalidInput(e.to_string()))?;
            scheduled_task::insert(
                self.wa()?,
                &NewScheduledTask {
                    id: ScheduledTaskId::new(),
                    kind: executor.kind().to_owned(),
                    subject: None,
                    config: "{}".to_owned(),
                    schedule,
                    enabled: true,
                    next_run_at: Some(next_run_after(&spec, now)),
                    created_at: now,
                    updated_at: now,
                },
            )
            .await?;
        }
        Ok(())
    }

    /// Delete a task. A missing id is a 404.
    pub async fn delete(&self, id: &ScheduledTaskId) -> Result<(), ServiceError> {
        let task = scheduled_task::find_by_id(&self.pool, id)
            .await?
            .ok_or_else(|| {
                ServiceError::Repository(mariner_db::models::ModelError::ScheduledTaskNotFound(
                    id.to_string(),
                ))
            })?;
        scheduled_task::delete(self.wa()?, id).await?;
        self.publish_updated(&task).await;
        Ok(())
    }

    /// Trigger one task immediately (ignoring its scheduling window).
    ///
    /// Fire-and-forget: the run queues for a free dispatch slot (so manual runs
    /// respect `max_concurrent_jobs`) and the HTTP request returns immediately.
    /// A missing id is a 404.
    pub async fn run_now(&self, id: &ScheduledTaskId) -> Result<(), ServiceError> {
        let now = util::now_secs()?;
        let task = scheduled_task::find_by_id(&self.pool, id)
            .await?
            .ok_or_else(|| {
                ServiceError::Repository(mariner_db::models::ModelError::ScheduledTaskNotFound(
                    id.to_string(),
                ))
            })?;
        // A queueable kind must run through the queue; otherwise
        // an operator-triggered run bypasses timeout/cancel/politeness.
        if let Some(queue) = self.queue.as_ref().and_then(|cell| cell.get()).cloned() {
            if self
                .registry
                .get(&task.kind)
                .is_some_and(|executor| executor.queue_policy().is_some())
            {
                let config =
                    serde_json::from_str(&task.config).unwrap_or_else(|_| serde_json::json!({}));
                queue
                    .enqueue(
                        super::super::queue::EnqueueRequest::new(task.kind.clone())
                            .subject(task.subject.clone())
                            .config(config)
                            .dedupe_key(Some(format!("run-now:{}", task.id))),
                    )
                    .await
                    .map_err(|e| match e {
                        crate::services::QueueError::Full => {
                            ServiceError::Unavailable("the job queue is full".to_owned())
                        }
                        other => ServiceError::Repository(
                            mariner_db::models::ModelError::DatabaseError(other.to_string()),
                        ),
                    })?;
                return Ok(());
            }
        }
        let this = self.clone();
        let slots = Arc::clone(&self.dispatch_slots);
        tokio::spawn(async move {
            let Ok(_permit) = slots.acquire_owned().await else {
                return;
            };
            this.dispatch(&task, now, true).await;
        });
        Ok(())
    }

    /// The registered task kinds and their metadata (admin UI discovery).
    pub fn job_kinds(&self) -> Vec<JobKindInfo> {
        self.registry.kind_infos()
    }

    /// The most recent runs of a task (newest first).
    pub async fn recent_runs(
        &self,
        id: &ScheduledTaskId,
        limit: i64,
    ) -> Result<Vec<mariner_db::models::TaskRun>, ServiceError> {
        Ok(scheduled_task::recent_runs(&self.pool, id, limit).await?)
    }

    /// Create a task. Rejects unknown kinds, a missing required subject, and a
    /// duplicate (kind, subject).
    pub async fn create(
        &self,
        kind: &str,
        subject: Option<String>,
        spec: &ScheduleSpec,
        enabled: bool,
    ) -> Result<ScheduledTask, ServiceError> {
        let executor = self
            .registry
            .get(kind)
            .ok_or_else(|| ServiceError::InvalidInput(format!("unknown task kind: {kind}")))?;
        if executor.requires_subject() && subject.is_none() {
            return Err(ServiceError::InvalidInput(format!(
                "task kind '{kind}' requires a subject"
            )));
        }
        if executor.requires_subject() {
            if let Some(subject) = subject.as_deref() {
                LibraryId::parse_str(subject).map_err(|e| {
                    ServiceError::InvalidInput(format!("invalid task subject: {e}"))
                })?;
            }
        }
        // A queue-only kind (no default schedule) has no meaningful config
        // outside its caller's payload — scheduling it would enqueue a
        // guaranteed failure every tick.
        if executor.queue_policy().is_some() && executor.default_spec().is_none() {
            return Err(ServiceError::InvalidInput(format!(
                "task kind '{kind}' can only be run on demand, not scheduled"
            )));
        }
        validate_schedule(kind, spec)?;
        if scheduled_task::find_by_kind_subject(&self.pool, kind, subject.as_deref())
            .await?
            .is_some()
        {
            return Err(ServiceError::InvalidInput(
                "a task for this kind and scope already exists".to_owned(),
            ));
        }
        let now = util::now_secs()?;
        let schedule =
            serde_json::to_string(spec).map_err(|e| ServiceError::InvalidInput(e.to_string()))?;
        let task = scheduled_task::insert(
            self.wa()?,
            &NewScheduledTask {
                id: ScheduledTaskId::new(),
                kind: kind.to_owned(),
                subject,
                config: "{}".to_owned(),
                schedule,
                enabled,
                next_run_at: Some(next_run_after(spec, now)),
                created_at: now,
                updated_at: now,
            },
        )
        .await?;
        self.publish_updated(&task).await;
        Ok(task)
    }

    /// Replace a task's schedule + enabled flag.
    pub async fn update(
        &self,
        id: &ScheduledTaskId,
        spec: &ScheduleSpec,
        enabled: bool,
    ) -> Result<(), ServiceError> {
        let task = scheduled_task::find_by_id(&self.pool, id)
            .await?
            .ok_or_else(|| {
                ServiceError::Repository(mariner_db::models::ModelError::ScheduledTaskNotFound(
                    id.to_string(),
                ))
            })?;
        validate_schedule(&task.kind, spec)?;
        let now = util::now_secs()?;
        let schedule =
            serde_json::to_string(spec).map_err(|e| ServiceError::InvalidInput(e.to_string()))?;
        let next = next_run_after(spec, now);
        scheduled_task::update_schedule(self.wa()?, id, &schedule, enabled, next, now).await?;
        self.publish_updated(&task).await;
        Ok(())
    }

    /// One tick: fire due enabled tasks into the free dispatch slots.
    ///
    /// Returns the number actually dispatched (not the number that was due), so
    /// callers can log an honest "fired" count.
    ///
    /// A permit is taken **before** spawning, never waited for inside the
    /// spawned task: a task left due because no slot was free is retried on the
    /// next tick, while a task already running is guarded by `running` and
    /// cannot be dispatched twice. Waiting inside the task would let the next
    /// tick spawn a duplicate for the same still-due row.
    pub async fn tick(&self, now: i64) -> Result<usize, ServiceError> {
        let due = scheduled_task::list_due(&self.pool, now).await?;
        let mut dispatched = 0;
        for task in due {
            // A long-running task can still be due (its next_run_at is only
            // advanced after the run). Skip it before taking a permit so the
            // returned count and the "fired" log reflect real work.
            {
                let running = self
                    .running
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                if running.contains(&task.id) {
                    continue;
                }
            }
            let Ok(_permit) = Arc::clone(&self.dispatch_slots).try_acquire_owned() else {
                // Slots are busy: leave this task due for a later tick rather
                // than queuing a waiter that a later tick could duplicate.
                break;
            };
            dispatched += 1;
            let this = self.clone();
            tokio::spawn(async move {
                // The permit moves in here and is released when the run ends,
                // so a panicking executor still frees its slot.
                let _permit = _permit;
                this.dispatch(&task, now, false).await;
            });
        }
        Ok(dispatched)
    }

    async fn dispatch(&self, task: &ScheduledTask, now: i64, force: bool) {
        // Re-read the row: the tick snapshot can be stale if another actor
        // completed or rescheduled the task between `list_due` and here.
        let task = match scheduled_task::find_by_id(&self.pool, &task.id).await {
            Ok(Some(current)) => current,
            Ok(None) => return,
            Err(e) => {
                tracing::warn!(
                    task_id = %task.id,
                    error = %e,
                    "scheduled task re-read failed"
                );
                return;
            }
        };
        // A scheduled tick must not run a task that was completed/rescheduled
        // or disabled after `list_due`; an explicit admin "run now" ignores the
        // window (but still re-reads so a deleted row cannot run).
        if !force && (!task.enabled || task.next_run_at.is_some_and(|next| next > now)) {
            return;
        }

        let Some(executor) = self.registry.get(&task.kind) else {
            tracing::warn!(kind = %task.kind, "scheduled task has no registered executor");
            // Park the orphan (e.g. a `warm_subtitles` task after the operator
            // turns pre-extraction off) far in the future so it stops firing
            // every tick; the admin can re-enable the feature or delete it.
            if let Some(wa) = self.write_actor.as_ref() {
                let _ = scheduled_task::mark_run(
                    wa,
                    &task.id,
                    &RunOutcome {
                        last_run_at: now,
                        next_run_at: now + 30 * 86_400,
                        status: "failed",
                        error: Some(format!("no executor registered for kind '{}'", task.kind)),
                        duration_ms: 0,
                        consecutive_failures: task.consecutive_failures + 1,
                    },
                )
                .await;
            }
            return;
        };
        {
            let mut running = self
                .running
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if !running.insert(task.id.clone()) {
                return;
            }
        }
        // Removes the id on both the normal path and a panic unwind, so a
        // crashing task can run again next window instead of being stuck.
        let _guard = RunningGuard {
            running: self.running.clone(),
            id: task.id.clone(),
        };

        let spec = serde_json::from_str::<ScheduleSpec>(&task.schedule).ok();
        let config: serde_json::Value =
            serde_json::from_str(&task.config).unwrap_or(serde_json::Value::Null);
        let started = std::time::Instant::now();
        let result = executor
            .run(JobContext {
                origin: JobOrigin::Scheduled(task.id.clone()),
                subject: task.subject.clone(),
                config,
                now,
                progress: ProgressReporter::noop(),
                cancel: CancelToken::new(),
            })
            .await;
        let duration_ms = started.elapsed().as_millis() as i64;

        let (status, error, failures) = match &result {
            Ok(_) => ("succeeded", None, 0),
            Err(e) => ("failed", Some(e.to_string()), task.consecutive_failures + 1),
        };
        let scheduled_next = spec
            .as_ref()
            .map(|spec| next_run_after(spec, now))
            .unwrap_or(now + 86_400);
        let next_run_at = if status == "failed" && failures < MAX_CONSECUTIVE_FAILURES {
            task.next_run_at.unwrap_or(scheduled_next)
        } else {
            scheduled_next
        };

        let summary = result.ok().and_then(|outcome| outcome.summary);
        let outcome = RunOutcome {
            last_run_at: now,
            next_run_at,
            status,
            error: error.clone(),
            duration_ms,
            consecutive_failures: failures,
        };
        if let Some(wa) = self.write_actor.as_ref() {
            if let Err(e) = scheduled_task::mark_run(wa, &task.id, &outcome).await {
                tracing::warn!(task_id = %task.id, error = %e, "scheduled task run record failed");
            }
            let _ = scheduled_task::insert_run(
                wa,
                &NewTaskRun {
                    id: TaskRunId::new(),
                    task_id: task.id.clone(),
                    started_at: now,
                    finished_at: util::now_secs().unwrap_or(now),
                    status: status.to_owned(),
                    summary,
                    error,
                },
            )
            .await;
            // Bounded history: drop runs beyond the newest N.
            let _ = scheduled_task::prune_runs(wa, &task.id, MAX_RUNS_PER_TASK).await;
        }
        // Let the admin UI refresh the Last-run badge live once the
        // fire-and-forget run has actually finished.
        self.publish_updated(&task).await;
    }
}

/// Clears the single-flight guard when dropped — including on a panic unwind,
/// so a crashed run does not wedge its task permanently.
struct RunningGuard {
    running: Arc<Mutex<HashSet<ScheduledTaskId>>>,
    id: ScheduledTaskId,
}

impl Drop for RunningGuard {
    fn drop(&mut self) {
        self.running
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&self.id);
    }
}
