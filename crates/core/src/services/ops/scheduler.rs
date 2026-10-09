//! Generic scheduled-task engine (MAR-067).
//!
//! One persisted, admin-visible scheduler drives every periodic server task.
//! The engine only schedules/dispatches (ADR-027): an [`ExecutorRegistry`] maps
//! a task `kind` to a [`JobExecutor`] that owns the actual work. Tasks are
//! `scheduled_tasks` rows; `task_runs` is run history.

use super::activity_feed::ActivityFeedService;
use super::maintenance::{ImageMaintenance, MaintenanceTask};
use crate::scanner::ScanOrchestratorService;
use crate::services::ServiceError;
use crate::services::{DownloadService, HlsService, RemuxService, SubtitleService};
use crate::util;
use crate::{LibraryId, ScheduledTaskId, TaskRunId};
use mariner_db::models::scheduled_task::{
    self, NewScheduledTask, NewTaskRun, RunOutcome, ScheduleSpec, ScheduledTask,
};
use mariner_db::write_actor::WriteActorHandle;
use sqlx::SqlitePool;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

/// Failed runs on a window before it advances anyway, so a permanently-broken
/// task stops retrying every tick.
const MAX_CONSECUTIVE_FAILURES: i64 = 3;

/// Run-history retention per task (ADR-074).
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
fn next_daily(now: i64, hour: u8, minute: u8, weekday: Option<u8>) -> i64 {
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

/// Reject schedules that would spin the engine: any task below 60 s, and a
/// scan below the 15-minute floor the per-library path also enforces.
fn validate_schedule(kind: &str, spec: &ScheduleSpec) -> Result<(), ServiceError> {
    if let ScheduleSpec::Interval { seconds } = spec {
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
    Ok(())
}

/// Context handed to an executor for one run.
#[derive(Debug, Clone)]
pub struct JobContext {
    pub task_id: ScheduledTaskId,
    /// Nullable scope ref (e.g. a library id).
    pub subject: Option<String>,
    pub config: serde_json::Value,
    pub now: i64,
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
}

/// An executor failure. The message is surfaced in the admin run history.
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
    /// Stable token stored in `scheduled_tasks.kind`.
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
    async fn run(&self, ctx: JobContext) -> Result<JobOutcome, JobError>;
}

/// `kind -> executor`. Unknown kinds are logged no-ops so a task written by a
/// newer build never crashes the scheduler.
#[derive(Default, Clone)]
pub struct ExecutorRegistry {
    executors: HashMap<&'static str, Arc<dyn JobExecutor>>,
}

impl ExecutorRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&mut self, executor: Arc<dyn JobExecutor>) {
        self.executors.insert(executor.kind(), executor);
    }

    pub fn get(&self, kind: &str) -> Option<Arc<dyn JobExecutor>> {
        self.executors.get(kind).cloned()
    }

    pub fn iter(&self) -> impl Iterator<Item = &Arc<dyn JobExecutor>> {
        self.executors.values()
    }
}

/// Schedules and dispatches tasks; never owns domain logic (ADR-027).
#[derive(Clone)]
pub struct SchedulerService {
    pool: SqlitePool,
    write_actor: Option<WriteActorHandle>,
    registry: ExecutorRegistry,
    events: Option<crate::events::EventBus>,
    running: Arc<Mutex<HashSet<ScheduledTaskId>>>,
}

impl SchedulerService {
    pub fn new(pool: SqlitePool, registry: ExecutorRegistry) -> Self {
        Self {
            pool,
            write_actor: None,
            registry,
            events: None,
            running: Arc::new(Mutex::new(HashSet::new())),
        }
    }

    pub fn with_write_actor(mut self, handle: WriteActorHandle) -> Self {
        self.write_actor = Some(handle);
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

    /// Trigger one task immediately (ignoring its window). Fire-and-forget —
    /// the executor may run for minutes, so the HTTP request must not await it.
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
        let this = self.clone();
        tokio::spawn(async move {
            this.dispatch(&task, now).await;
        });
        Ok(())
    }

    /// The registered task kinds and their metadata (admin UI discovery).
    pub fn job_kinds(&self) -> Vec<JobKindInfo> {
        let mut kinds: Vec<JobKindInfo> = self
            .registry
            .iter()
            .map(|executor| JobKindInfo {
                kind: executor.kind(),
                label: executor.label(),
                requires_subject: executor.requires_subject(),
                default_spec: executor.default_spec(),
            })
            .collect();
        kinds.sort_by_key(|info| info.kind);
        kinds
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

    /// One tick: fire every due enabled task. Each runs in its own task so a
    /// panicking executor cannot stop the engine (or the rest of the tick).
    pub async fn tick(&self, now: i64) -> Result<usize, ServiceError> {
        let due = scheduled_task::list_due(&self.pool, now).await?;
        let count = due.len();
        for task in due {
            let this = self.clone();
            tokio::spawn(async move {
                this.dispatch(&task, now).await;
            });
        }
        Ok(count)
    }

    async fn dispatch(&self, task: &ScheduledTask, now: i64) {
        let Some(executor) = self.registry.get(&task.kind) else {
            tracing::warn!(kind = %task.kind, "scheduled task has no registered executor");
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
                task_id: task.id.clone(),
                subject: task.subject.clone(),
                config,
                now,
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
            // Bounded history (ADR-074): drop runs beyond the newest N.
            let _ = scheduled_task::prune_runs(wa, &task.id, MAX_RUNS_PER_TASK).await;
        }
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

// ── Executors ───────────────────────────────────────────────────────────────

/// `kind = "scan"`: start the library's scan. A busy library is success (the
/// next window fires normally) so it is never retried every tick.
pub struct ScanLibraryExecutor {
    scanner: ScanOrchestratorService,
}

impl ScanLibraryExecutor {
    pub fn new(scanner: ScanOrchestratorService) -> Self {
        Self { scanner }
    }
}

#[async_trait::async_trait]
impl JobExecutor for ScanLibraryExecutor {
    fn kind(&self) -> &'static str {
        "scan"
    }

    fn label(&self) -> &'static str {
        "Library scan"
    }

    fn requires_subject(&self) -> bool {
        true
    }

    async fn run(&self, ctx: JobContext) -> Result<JobOutcome, JobError> {
        let subject = ctx
            .subject
            .ok_or_else(|| JobError::new("scan task requires a library subject"))?;
        let library_id =
            LibraryId::parse_str(&subject).map_err(|e| JobError::new(e.to_string()))?;
        match self.scanner.start(library_id).await {
            Ok(()) => Ok(JobOutcome::default()),
            Err(crate::scanner::ScanOrchestratorError::Busy)
            | Err(crate::scanner::ScanOrchestratorError::AlreadyScanning) => Ok(JobOutcome {
                summary: Some("skipped — library busy".to_owned()),
            }),
            Err(e) => Err(JobError::new(e.to_string())),
        }
    }
}

/// `kind = "image_maintenance"`: the artwork cache pass.
pub struct ImageMaintenanceExecutor {
    maintenance: ImageMaintenance,
}

impl ImageMaintenanceExecutor {
    pub fn new(maintenance: ImageMaintenance) -> Self {
        Self { maintenance }
    }
}

#[async_trait::async_trait]
impl JobExecutor for ImageMaintenanceExecutor {
    fn kind(&self) -> &'static str {
        "image_maintenance"
    }

    fn label(&self) -> &'static str {
        "Artwork cache maintenance"
    }

    fn default_spec(&self) -> Option<ScheduleSpec> {
        Some(ScheduleSpec::Daily { hour: 4, minute: 0 })
    }

    async fn run(&self, ctx: JobContext) -> Result<JobOutcome, JobError> {
        let report = self.maintenance.run(ctx.now).await;
        Ok(JobOutcome {
            summary: Some(format!(
                "freed {} bytes, cleared {} rows",
                report.bytes_freed, report.rows_cleared
            )),
        })
    }
}

/// `kind = "activity_prune"`: drop expired activity-feed rows.
pub struct ActivityPruneExecutor {
    feed: ActivityFeedService,
}

impl ActivityPruneExecutor {
    pub fn new(feed: ActivityFeedService) -> Self {
        Self { feed }
    }
}

#[async_trait::async_trait]
impl JobExecutor for ActivityPruneExecutor {
    fn kind(&self) -> &'static str {
        "activity_prune"
    }

    fn label(&self) -> &'static str {
        "Activity feed prune"
    }

    fn default_spec(&self) -> Option<ScheduleSpec> {
        Some(ScheduleSpec::Interval { seconds: 3600 })
    }

    async fn run(&self, ctx: JobContext) -> Result<JobOutcome, JobError> {
        let pruned = self
            .feed
            .prune_expired(ctx.now)
            .await
            .map_err(|e| JobError::new(e.to_string()))?;
        Ok(JobOutcome {
            summary: Some(format!("pruned {pruned} rows")),
        })
    }
}

/// `kind = "cleanup_downloads"`: expire cached downloads past their TTL.
pub struct DownloadCleanupExecutor {
    downloads: DownloadService,
}

impl DownloadCleanupExecutor {
    pub fn new(downloads: DownloadService) -> Self {
        Self { downloads }
    }
}

#[async_trait::async_trait]
impl JobExecutor for DownloadCleanupExecutor {
    fn kind(&self) -> &'static str {
        "cleanup_downloads"
    }

    fn label(&self) -> &'static str {
        "Download cache cleanup"
    }

    fn default_spec(&self) -> Option<ScheduleSpec> {
        Some(ScheduleSpec::Interval { seconds: 1800 })
    }

    async fn run(&self, _ctx: JobContext) -> Result<JobOutcome, JobError> {
        let n = self
            .downloads
            .cleanup_expired()
            .await
            .map_err(|e| JobError::new(e.to_string()))?;
        Ok(JobOutcome {
            summary: Some(format!("removed {n}")),
        })
    }
}

/// `kind = "cleanup_hls"`: drop expired HLS session dirs.
pub struct HlsCleanupExecutor {
    hls: HlsService,
}

impl HlsCleanupExecutor {
    pub fn new(hls: HlsService) -> Self {
        Self { hls }
    }
}

#[async_trait::async_trait]
impl JobExecutor for HlsCleanupExecutor {
    fn kind(&self) -> &'static str {
        "cleanup_hls"
    }

    fn label(&self) -> &'static str {
        "HLS session cleanup"
    }

    fn default_spec(&self) -> Option<ScheduleSpec> {
        Some(ScheduleSpec::Interval { seconds: 1800 })
    }

    async fn run(&self, _ctx: JobContext) -> Result<JobOutcome, JobError> {
        let n = self
            .hls
            .cleanup_expired()
            .await
            .map_err(|e| JobError::new(e.to_string()))?;
        Ok(JobOutcome {
            summary: Some(format!("removed {n}")),
        })
    }
}

/// `kind = "cleanup_remux"`: drop cached fMP4 fragments past their TTL.
pub struct RemuxCleanupExecutor {
    remux: RemuxService,
}

impl RemuxCleanupExecutor {
    pub fn new(remux: RemuxService) -> Self {
        Self { remux }
    }
}

#[async_trait::async_trait]
impl JobExecutor for RemuxCleanupExecutor {
    fn kind(&self) -> &'static str {
        "cleanup_remux"
    }

    fn label(&self) -> &'static str {
        "Remux cache cleanup"
    }

    fn default_spec(&self) -> Option<ScheduleSpec> {
        Some(ScheduleSpec::Interval { seconds: 1800 })
    }

    async fn run(&self, _ctx: JobContext) -> Result<JobOutcome, JobError> {
        let n = self
            .remux
            .cleanup_expired()
            .await
            .map_err(|e| JobError::new(e.to_string()))?;
        Ok(JobOutcome {
            summary: Some(format!("removed {n}")),
        })
    }
}

/// `kind = "warm_subtitles"`: pre-extract embedded text subtitle tracks.
pub struct SubtitleWarmExecutor {
    subtitles: SubtitleService,
}

impl SubtitleWarmExecutor {
    pub fn new(subtitles: SubtitleService) -> Self {
        Self { subtitles }
    }
}

#[async_trait::async_trait]
impl JobExecutor for SubtitleWarmExecutor {
    fn kind(&self) -> &'static str {
        "warm_subtitles"
    }

    fn label(&self) -> &'static str {
        "Subtitle pre-extraction"
    }

    fn default_spec(&self) -> Option<ScheduleSpec> {
        Some(ScheduleSpec::Interval { seconds: 1800 })
    }

    async fn run(&self, _ctx: JobContext) -> Result<JobOutcome, JobError> {
        let warmed = self
            .subtitles
            .warm_pending(200)
            .await
            .map_err(|e| JobError::new(e.to_string()))?;
        Ok(JobOutcome {
            summary: Some(format!("warmed {warmed} items")),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interval_advances_by_seconds() {
        assert_eq!(
            next_run_after(&ScheduleSpec::Interval { seconds: 3600 }, 1_000),
            4_600
        );
    }

    #[test]
    fn daily_picks_today_or_tomorrow() {
        // 2026-01-01T00:00:00Z
        let midnight = 1_767_225_600;
        assert_eq!(next_daily(midnight, 4, 0, None), midnight + 4 * 3600);
        assert_eq!(
            next_daily(midnight + 5 * 3600, 4, 0, None),
            midnight + 24 * 3600 + 4 * 3600
        );
    }

    #[test]
    fn weekly_lands_on_the_target_weekday() {
        // 2026-01-01 is a Thursday; weekly on Monday (index 0) must be later.
        let thursday = 1_767_225_600;
        let next = next_daily(thursday, 9, 0, Some(0));
        assert_eq!((next.div_euclid(86_400) + 3).rem_euclid(7), 0);
        assert!(next > thursday);
    }

    struct StubExecutor {
        kind: &'static str,
    }

    #[async_trait::async_trait]
    impl JobExecutor for StubExecutor {
        fn kind(&self) -> &'static str {
            self.kind
        }
        fn label(&self) -> &'static str {
            "stub"
        }
        fn default_spec(&self) -> Option<ScheduleSpec> {
            Some(ScheduleSpec::Interval { seconds: 60 })
        }
        async fn run(&self, _ctx: JobContext) -> Result<JobOutcome, JobError> {
            Ok(JobOutcome::default())
        }
    }

    #[tokio::test]
    async fn scheduler_tick_fires_due_and_seeds_once() {
        use crate::test_support::test_db;
        let db = test_db().await;
        let mut registry = ExecutorRegistry::new();
        registry.register(Arc::new(StubExecutor { kind: "stub" }));
        let service =
            SchedulerService::new(db.pool.clone(), registry).with_write_actor(db.handle.clone());

        service.ensure_seeded().await.expect("seed");
        service.ensure_seeded().await.expect("seed again");
        assert_eq!(service.list().await.unwrap().len(), 1, "seeded once");

        // Not due yet.
        let now = crate::test_support::now_secs();
        assert_eq!(service.tick(now).await.unwrap(), 0);

        // Force due.
        let task = service.list().await.unwrap().pop().unwrap();
        mariner_db::models::scheduled_task::update_schedule(
            &db.handle,
            &task.id,
            &task.schedule,
            true,
            now - 1,
            now - 1,
        )
        .await
        .unwrap();
        assert_eq!(service.tick(now).await.unwrap(), 1);

        // `tick` dispatches asynchronously (a panicking job must not stop the
        // engine), so poll until the spawned run records its outcome.
        let mut after = task.clone();
        for _ in 0..100 {
            after = service.list().await.unwrap().pop().unwrap();
            if after.last_status.is_some() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert_eq!(after.last_status.as_deref(), Some("succeeded"));
        assert!(after.next_run_at.unwrap() > now);
    }
}
