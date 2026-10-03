//! Schedule service — per-library scan scheduling.
//!
//! One business capability: run libraries on a timer. The background tick
//! (spawned in the binary crate) fires due schedules through the scan
//! orchestrator; a busy library is skipped silently and its window stays put.

use crate::scanner::ScanOrchestratorService;
use crate::LibraryId;
use mariner_db::models::error::ModelError;
use mariner_db::models::scan_schedule::{self, ScanSchedule, UpsertScanSchedule};
use mariner_db::write_actor::WriteActorHandle;
use sqlx::SqlitePool;
use std::sync::Arc;
use thiserror::Error;

/// Minimum scheduling interval — the schema CHECK mirrors this.
pub const MIN_INTERVAL_MINUTES: i64 = 15;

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

/// Scan scheduling: upsert/list/delete + the background tick.
#[derive(Clone)]
pub struct ScheduleService {
    pool: SqlitePool,
    write_actor: Option<WriteActorHandle>,
    scanner: ScanOrchestratorService,
    events: Option<crate::events::EventBus>,
    /// Consecutive non-busy start failures per library. After the threshold
    /// the window advances anyway, so a permanently-failing schedule (e.g. a
    /// vanished library path) stops warning on every tick instead of forever.
    consecutive_failures: Arc<std::sync::Mutex<std::collections::HashMap<LibraryId, u32>>>,
}

/// How many consecutive non-busy start failures before a schedule's window
/// is advanced despite the failure (stops the every-tick retry/warn loop).
const MAX_CONSECUTIVE_FAILURES: u32 = 3;

impl ScheduleService {
    pub fn new(pool: SqlitePool, scanner: ScanOrchestratorService) -> Self {
        Self {
            pool,
            write_actor: None,
            scanner,
            events: None,
            consecutive_failures: Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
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

    /// Every schedule.
    pub async fn list(&self) -> Result<Vec<ScanSchedule>, ScheduleError> {
        Ok(scan_schedule::find_all(&self.pool).await?)
    }

    /// The schedule for one library, if any.
    pub async fn get(&self, library_id: LibraryId) -> Result<ScanSchedule, ScheduleError> {
        scan_schedule::find_by_library_id(&self.pool, library_id.clone())
            .await?
            .ok_or_else(|| ScheduleError::NotFound(library_id.to_string()))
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
        let existing = scan_schedule::find_by_library_id(&self.pool, library_id.clone()).await?;
        let next_run_at = existing
            .and_then(|s| s.next_run_at)
            .unwrap_or_else(|| now + interval_minutes * 60);
        let schedule = scan_schedule::upsert(
            self.wa()?,
            &UpsertScanSchedule {
                library_id: library_id.clone(),
                enabled,
                interval_minutes,
                next_run_at: Some(next_run_at),
                last_run_at: None,
                created_at: now,
                updated_at: now,
            },
        )
        .await?;
        self.publish_updated(&library_id).await;
        Ok(schedule)
    }

    /// Remove the schedule for a library. Idempotent.
    pub async fn delete(&self, library_id: LibraryId) -> Result<(), ScheduleError> {
        scan_schedule::delete_by_library(self.wa()?, library_id.clone()).await?;
        self.publish_updated(&library_id).await;
        Ok(())
    }

    /// `scan_schedule.updated` on every create/update/delete — one event name
    /// for the whole lifecycle (the SSE/webhook consumers only need to know
    /// that a library's schedule changed).
    async fn publish_updated(&self, library_id: &LibraryId) {
        if let Some(bus) = &self.events {
            bus.publish(&crate::events::ScanScheduleUpdated {
                library_id: library_id.to_string(),
            })
            .await;
        }
    }

    /// One tick: fire every due enabled schedule. A busy library is skipped
    /// silently and its `next_run_at` stays put — the window only advances on
    /// a successful start (or after `MAX_CONSECUTIVE_FAILURES` non-busy
    /// failures, so a permanently-broken schedule can't retry forever).
    pub async fn tick(&self, now: i64) -> Result<usize, ScheduleError> {
        let due = scan_schedule::list_due(&self.pool, now).await?;
        let mut fired = 0;
        for schedule in due {
            match self.scanner.start(schedule.library_id.clone()).await {
                Ok(()) => {
                    self.note_success(&schedule.library_id);
                    let next = match schedule.next_run_at {
                        Some(last_window) => last_window.max(now) + schedule.interval_minutes * 60,
                        None => now + schedule.interval_minutes * 60,
                    };
                    if let Err(e) =
                        scan_schedule::mark_next_run(self.wa()?, schedule.id.clone(), now, next)
                            .await
                    {
                        // A failed window advance must not abort the remaining
                        // due schedules — log and keep going; the window stays
                        // put so the next tick retries it.
                        tracing::warn!(
                            schedule_id = %schedule.id,
                            library_id = %schedule.library_id,
                            error = %e,
                            "scheduled scan window advance failed"
                        );
                        continue;
                    }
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
                    // Repeated failures: advance the window after the
                    // threshold so the schedule isn't retried (and warned on)
                    // every tick forever. The failure itself is logged above.
                    if self.note_failure(&schedule.library_id) >= MAX_CONSECUTIVE_FAILURES {
                        let next = schedule.next_run_at.map_or(now, |w| w.max(now))
                            + schedule.interval_minutes * 60;
                        if let Err(e) =
                            scan_schedule::mark_next_run(self.wa()?, schedule.id.clone(), now, next)
                                .await
                        {
                            tracing::warn!(
                                schedule_id = %schedule.id,
                                library_id = %schedule.library_id,
                                error = %e,
                                "repeated-failure window advance failed"
                            );
                        }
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
        assert!(
            schedule.next_run_at.unwrap() > now,
            "a new schedule never fires instantly"
        );

        // Upsert again — same library, one row (UNIQUE(library_id)).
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

        // Not yet due (next_run = now + 30min).
        assert_eq!(service.tick(now).await.expect("tick"), 0);

        // Force the window into the past.
        let schedule = service.get(lib.id.clone()).await.expect("get");
        mariner_db::models::scan_schedule::mark_next_run(
            &db.handle,
            schedule.id.clone(),
            now - 120,
            now - 60,
        )
        .await
        .expect("force due");

        assert_eq!(service.tick(now).await.expect("tick due"), 1);
        let after = service.get(lib.id).await.expect("get after");
        assert_eq!(after.last_run_at, Some(now));
        assert!(
            after.next_run_at.unwrap() >= now + 30 * 60,
            "window advances by the interval"
        );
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
        let mut bus = EventBus::new();
        bus.subscribe(capture.clone());
        let events = EventBus::new();
        let orch = ScanOrchestratorService::new(
            db.pool.clone(),
            ScannerService::with_event_bus(db.pool.clone(), events.clone()),
            events,
            Some(db.handle.clone()),
        );
        let service = ScheduleService::new(db.pool.clone(), orch)
            .with_write_actor(db.handle.clone())
            .with_events(bus);

        service
            .upsert(lib.id.clone(), 60, true)
            .await
            .expect("upsert");
        assert_eq!(
            capture.names.lock().unwrap().len(),
            1,
            "upsert publishes scan_schedule.updated"
        );

        service.delete(lib.id).await.expect("delete");
        assert_eq!(
            capture.names.lock().unwrap().len(),
            2,
            "delete publishes scan_schedule.updated"
        );
    }
}
