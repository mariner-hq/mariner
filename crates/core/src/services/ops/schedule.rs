//! Scan scheduling — per-library scans backed by the generic
//! `scheduled_tasks` store (kind `"scan"`, subject = library id).
//!
//! Kept as a thin, scan-specific facade over the generic store so the
//! per-library schedule API and its consumers stay unchanged; the generic
//! engine (MAR-067) builds on the same table.

use crate::scanner::ScanOrchestratorService;
use crate::{LibraryId, ScheduledTaskId};
use mariner_db::models::error::ModelError;
use mariner_db::models::scheduled_task::{
    self, NewScheduledTask, RunOutcome, ScheduleSpec, ScheduledTask,
};
use mariner_db::write_actor::WriteActorHandle;
use sqlx::SqlitePool;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use thiserror::Error;

/// Minimum scheduling interval — the generic scheduler's floor for scans.
pub const MIN_INTERVAL_MINUTES: i64 = 15;

/// The task kind scan schedules use.
const SCAN_KIND: &str = "scan";

/// Errors from the schedule service.
#[derive(Error, Debug)]
pub enum ScheduleError {
    /// A repository error surfaced by the underlying query.
    #[error(transparent)]
    Repository(#[from] ModelError),

    /// The interval is below the 15-minute floor.
    #[error("scan schedule interval must be at least {MIN_INTERVAL_MINUTES} minutes")]
    InvalidInterval,

    /// No schedule exists for this library.
    #[error("no scan schedule for library {0}")]
    NotFound(String),

    /// The single-writer handle was not attached.
    #[error("write actor is not configured")]
    WriteActorNotConfigured,
}

/// A per-library scan schedule — the domain view of a `kind = "scan"` task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanSchedule {
    pub id: ScheduledTaskId,
    pub library_id: LibraryId,
    pub enabled: bool,
    pub interval_minutes: i64,
    pub next_run_at: Option<i64>,
    pub last_run_at: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

impl ScanSchedule {
    /// Build the view from a scan task; `None` for a malformed row.
    fn from_task(task: &ScheduledTask) -> Option<Self> {
        let library_id = LibraryId::parse_str(task.subject.as_deref()?).ok()?;
        let seconds = match serde_json::from_str::<ScheduleSpec>(&task.schedule).ok()? {
            ScheduleSpec::Interval { seconds } => seconds,
            _ => return None,
        };
        Some(ScanSchedule {
            id: task.id.clone(),
            library_id,
            enabled: task.enabled,
            interval_minutes: (seconds / 60) as i64,
            next_run_at: task.next_run_at,
            last_run_at: task.last_run_at,
            created_at: task.created_at,
            updated_at: task.updated_at,
        })
    }
}

/// Consecutive non-busy start failures before a schedule's window advances
/// anyway, so a permanently-failing schedule stops retrying every tick.
const MAX_CONSECUTIVE_FAILURES: u32 = 3;

/// Scan scheduling: upsert/list/delete + the background tick, over the generic
/// scheduled-task store.
#[derive(Clone)]
pub struct ScheduleService {
    pool: SqlitePool,
    write_actor: Option<WriteActorHandle>,
    scanner: ScanOrchestratorService,
    events: Option<crate::events::EventBus>,
    /// Consecutive non-busy start failures per library.
    consecutive_failures: Arc<Mutex<HashMap<LibraryId, u32>>>,
}

impl ScheduleService {
    pub fn new(pool: SqlitePool, scanner: ScanOrchestratorService) -> Self {
        Self {
            pool,
            write_actor: None,
            scanner,
            events: None,
            consecutive_failures: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    /// Attach the write actor. Called from the binary crate.
    pub fn with_write_actor(mut self, handle: WriteActorHandle) -> Self {
        self.write_actor = Some(handle);
        self
    }

    /// Attach the event bus so `scan_schedule.updated` reaches subscribers.
    pub fn with_events(mut self, events: crate::events::EventBus) -> Self {
        self.events = Some(events);
        self
    }

    fn wa(&self) -> Result<&WriteActorHandle, ScheduleError> {
        self.write_actor
            .as_ref()
            .ok_or(ScheduleError::WriteActorNotConfigured)
    }

    /// Every scan schedule.
    pub async fn list(&self) -> Result<Vec<ScanSchedule>, ScheduleError> {
        let tasks = scheduled_task::list_kind(&self.pool, SCAN_KIND).await?;
        Ok(tasks.iter().filter_map(ScanSchedule::from_task).collect())
    }

    /// The schedule for one library, if any.
    pub async fn get(&self, library_id: LibraryId) -> Result<ScanSchedule, ScheduleError> {
        let task =
            scheduled_task::find_by_kind_subject(&self.pool, SCAN_KIND, Some(library_id.as_str()))
                .await?
                .and_then(|task| ScanSchedule::from_task(&task))
                .ok_or_else(|| ScheduleError::NotFound(library_id.to_string()))?;
        Ok(task)
    }

    /// Create or replace the schedule for a library. A new schedule never
    /// fires instantly — its first window starts one interval out.
    pub async fn upsert(
        &self,
        library_id: LibraryId,
        interval_minutes: i64,
        enabled: bool,
    ) -> Result<ScanSchedule, ScheduleError> {
        if interval_minutes < MIN_INTERVAL_MINUTES {
            return Err(ScheduleError::InvalidInterval);
        }
        let now = crate::util::now_secs()?;
        let spec = ScheduleSpec::Interval {
            seconds: (interval_minutes as u64) * 60,
        };
        let schedule = serde_json::to_string(&spec)
            .map_err(|e| ScheduleError::Repository(ModelError::DatabaseError(e.to_string())))?;

        let existing =
            scheduled_task::find_by_kind_subject(&self.pool, SCAN_KIND, Some(library_id.as_str()))
                .await?;

        let task = match existing {
            Some(existing) => {
                let next_run_at = existing
                    .next_run_at
                    .unwrap_or_else(|| now + interval_minutes * 60);
                scheduled_task::update_schedule(
                    self.wa()?,
                    &existing.id,
                    &schedule,
                    enabled,
                    next_run_at,
                    now,
                )
                .await?;
                scheduled_task::find_by_id(&self.pool, &existing.id)
                    .await?
                    .unwrap_or(existing)
            }
            None => {
                scheduled_task::insert(
                    self.wa()?,
                    &NewScheduledTask {
                        id: ScheduledTaskId::new(),
                        kind: SCAN_KIND.to_owned(),
                        subject: Some(library_id.to_string()),
                        config: "{}".to_owned(),
                        schedule,
                        enabled,
                        next_run_at: Some(now + interval_minutes * 60),
                        created_at: now,
                        updated_at: now,
                    },
                )
                .await?
            }
        };

        self.publish_updated(&library_id).await;
        ScanSchedule::from_task(&task)
            .ok_or_else(|| ScheduleError::NotFound(library_id.to_string()))
    }

    /// Remove the schedule for a library. Idempotent.
    pub async fn delete(&self, library_id: LibraryId) -> Result<(), ScheduleError> {
        scheduled_task::delete_by_kind_subject(self.wa()?, SCAN_KIND, library_id.as_str()).await?;
        self.publish_updated(&library_id).await;
        Ok(())
    }

    /// `scan_schedule.updated` on every create/update/delete.
    async fn publish_updated(&self, library_id: &LibraryId) {
        if let Some(bus) = &self.events {
            bus.publish(&crate::events::ScanScheduleUpdated {
                library_id: library_id.to_string(),
            })
            .await;
        }
    }

    /// One tick: fire every due enabled scan schedule. A busy library is
    /// skipped silently and its window stays put — the window only advances on
    /// a successful start (or after [`MAX_CONSECUTIVE_FAILURES`] non-busy
    /// failures, so a permanently-broken schedule can't retry forever).
    pub async fn tick(&self, now: i64) -> Result<usize, ScheduleError> {
        let due = scheduled_task::list_due(&self.pool, now).await?;
        let mut fired = 0;
        for task in due {
            if task.kind != SCAN_KIND {
                continue;
            }
            let Some(schedule) = ScanSchedule::from_task(&task) else {
                continue;
            };
            match self.scanner.start(schedule.library_id.clone()).await {
                Ok(()) => {
                    self.note_success(&schedule.library_id);
                    let next = match task.next_run_at {
                        Some(last_window) => last_window.max(now) + schedule.interval_minutes * 60,
                        None => now + schedule.interval_minutes * 60,
                    };
                    scheduled_task::mark_run(
                        self.wa()?,
                        &task.id,
                        &RunOutcome {
                            last_run_at: now,
                            next_run_at: next,
                            status: "succeeded",
                            error: None,
                            duration_ms: 0,
                            consecutive_failures: 0,
                        },
                    )
                    .await?;
                    fired += 1;
                }
                Err(crate::scanner::ScanOrchestratorError::Busy)
                | Err(crate::scanner::ScanOrchestratorError::AlreadyScanning) => {
                    tracing::debug!(
                        library_id = %schedule.library_id,
                        "scheduled scan skipped — library busy"
                    );
                }
                Err(e) => {
                    tracing::warn!(
                        library_id = %schedule.library_id,
                        error = %e,
                        "scheduled scan start failed"
                    );
                    let failures = self.note_failure(&schedule.library_id);
                    if failures >= MAX_CONSECUTIVE_FAILURES {
                        let next = task.next_run_at.map_or(now, |w| w.max(now))
                            + schedule.interval_minutes * 60;
                        let _ = scheduled_task::mark_run(
                            self.wa()?,
                            &task.id,
                            &RunOutcome {
                                last_run_at: now,
                                next_run_at: next,
                                status: "failed",
                                error: Some(e.to_string()),
                                duration_ms: 0,
                                consecutive_failures: failures as i64,
                            },
                        )
                        .await;
                    }
                }
            }
        }
        Ok(fired)
    }

    /// Record a successful start — clears the failure counter.
    fn note_success(&self, library_id: &LibraryId) {
        self.consecutive_failures
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(library_id);
    }

    /// Record a non-busy start failure; returns the new consecutive count.
    fn note_failure(&self, library_id: &LibraryId) -> u32 {
        let mut failures = self
            .consecutive_failures
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let count = failures.entry(library_id.clone()).or_insert(0);
        *count = count.saturating_add(1);
        *count
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scanner::ScannerService;
    use crate::test_support::{now_secs, seed_library, test_db};
    use mariner_db::models::library::LibraryType;

    fn svc(db: &crate::test_support::TestDb) -> ScheduleService {
        let events = crate::events::EventBus::new();
        let orch = ScanOrchestratorService::new(
            db.pool.clone(),
            ScannerService::with_event_bus(db.pool.clone(), events.clone()),
            events.clone(),
            Some(db.handle.clone()),
        );
        ScheduleService::new(db.pool.clone(), orch).with_write_actor(db.handle.clone())
    }

    /// Force a scan task's window into the past so the next tick fires it.
    async fn force_due(db: &crate::test_support::TestDb, library_id: &LibraryId, now: i64) {
        let task =
            scheduled_task::find_by_kind_subject(&db.pool, SCAN_KIND, Some(library_id.as_str()))
                .await
                .expect("find task")
                .expect("task exists");
        scheduled_task::update_schedule(
            &db.handle,
            &task.id,
            &task.schedule,
            true,
            now - 60,
            now - 120,
        )
        .await
        .expect("force due");
    }

    #[tokio::test]
    async fn upsert_rejects_intervals_below_the_floor() {
        let db = test_db().await;
        let lib = seed_library(&db.handle, "Movies", LibraryType::Movie, "/media/movies").await;
        let service = svc(&db);
        let err = service
            .upsert(lib.id, 10, true)
            .await
            .expect_err("too small");
        assert!(matches!(err, ScheduleError::InvalidInterval));
    }

    #[tokio::test]
    async fn upsert_list_get_delete_round_trip() {
        let db = test_db().await;
        let lib = seed_library(&db.handle, "Movies", LibraryType::Movie, "/media/movies").await;
        let service = svc(&db);

        let schedule = service
            .upsert(lib.id.clone(), 60, true)
            .await
            .expect("upsert");
        assert_eq!(schedule.interval_minutes, 60);
        assert!(schedule.enabled);
        let now = now_secs();
        assert!(schedule.next_run_at.unwrap() > now);

        let again = service
            .upsert(lib.id.clone(), 30, false)
            .await
            .expect("upsert 2");
        assert_eq!(again.interval_minutes, 30);
        assert!(!again.enabled);
        assert_eq!(service.list().await.expect("list").len(), 1);

        assert!(service.get(lib.id.clone()).await.is_ok());
        service.delete(lib.id.clone()).await.expect("delete");
        let err = service.get(lib.id).await.expect_err("gone");
        assert!(matches!(err, ScheduleError::NotFound(_)));
    }

    #[tokio::test]
    async fn tick_fires_due_schedule_and_advances_the_window() {
        let db = test_db().await;
        let dir = tempfile::tempdir().expect("tempdir");
        let lib = seed_library(
            &db.handle,
            "Movies",
            LibraryType::Movie,
            dir.path().to_string_lossy().as_ref(),
        )
        .await;
        let service = svc(&db);
        let now = now_secs();
        service
            .upsert(lib.id.clone(), 30, true)
            .await
            .expect("upsert");

        assert_eq!(service.tick(now).await.expect("tick"), 0);
        force_due(&db, &lib.id, now).await;
        assert_eq!(service.tick(now).await.expect("tick due"), 1);

        let after = service.get(lib.id).await.expect("get after");
        assert_eq!(after.last_run_at, Some(now));
        assert!(after.next_run_at.unwrap() >= now + 30 * 60);
    }

    #[tokio::test]
    async fn upsert_and_delete_publish_scan_schedule_updated() {
        use crate::events::{DomainEvent, EventBus, EventSubscriber};
        use std::sync::{Arc, Mutex};

        #[derive(Default, Clone)]
        struct Capture {
            names: Arc<Mutex<Vec<String>>>,
        }
        #[async_trait::async_trait]
        impl EventSubscriber for Capture {
            fn interested_in(&self, event: &dyn DomainEvent) -> bool {
                event.event_name() == "scan_schedule.updated"
            }
            async fn handle(&self, event: &dyn DomainEvent) {
                self.names
                    .lock()
                    .unwrap()
                    .push(event.event_name().to_owned());
            }
        }

        let db = test_db().await;
        let lib = seed_library(&db.handle, "Movies", LibraryType::Movie, "/media/movies").await;
        let capture = Capture::default();
        let mut captured = EventBus::new();
        captured.subscribe(capture.clone());
        let scan_events = EventBus::new();
        let orch = ScanOrchestratorService::new(
            db.pool.clone(),
            ScannerService::with_event_bus(db.pool.clone(), scan_events.clone()),
            scan_events,
            Some(db.handle.clone()),
        );
        let service = ScheduleService::new(db.pool.clone(), orch)
            .with_write_actor(db.handle.clone())
            .with_events(captured);

        service
            .upsert(lib.id.clone(), 60, true)
            .await
            .expect("upsert");
        assert_eq!(capture.names.lock().unwrap().len(), 1);
        service.delete(lib.id).await.expect("delete");
        assert_eq!(capture.names.lock().unwrap().len(), 2);
    }
}
