//! Scan-schedule CRUD — per-library scans stored as generic `scheduled_tasks`
//! (kind `"scan"`, subject = library id). The scheduler engine ticks
//! and dispatches them; this module is the scan-shaped view the per-library
//! API reads and writes.

use crate::{LibraryId, ScheduledTaskId};
use mariner_db::models::error::ModelError;
use mariner_db::models::scheduled_task::{self, NewScheduledTask, ScheduleSpec, ScheduledTask};
use mariner_db::write_actor::WriteActorHandle;
use sqlx::SqlitePool;
use thiserror::Error;

/// Minimum scheduling interval.
pub const MIN_INTERVAL_MINUTES: i64 = 15;

/// The task kind scan schedules use.
pub const SCAN_KIND: &str = "scan";

/// Errors from the schedule service.
#[derive(Error, Debug)]
#[non_exhaustive]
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
    pub fn from_task(task: &ScheduledTask) -> Option<Self> {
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

/// Per-library scan-schedule CRUD over the generic scheduled-task store.
#[derive(Clone)]
pub struct ScheduleService {
    pool: SqlitePool,
    write_actor: Option<WriteActorHandle>,
    events: Option<crate::events::EventBus>,
}

impl ScheduleService {
    pub fn new(pool: SqlitePool) -> Self {
        Self {
            pool,
            write_actor: None,
            events: None,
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{seed_library, test_db};
    use mariner_db::models::library::LibraryType;

    fn svc(db: &crate::test_support::TestDb) -> ScheduleService {
        ScheduleService::new(db.pool.clone()).with_write_actor(db.handle.clone())
    }

    #[tokio::test]
    async fn upsert_rejects_intervals_below_the_floor() {
        let db = test_db().await;
        let lib = seed_library(&db.handle, "Movies", LibraryType::Movie, "/media/movies").await;
        let err = svc(&db)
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

        let again = service
            .upsert(lib.id.clone(), 30, false)
            .await
            .expect("upsert 2");
        assert_eq!(again.interval_minutes, 30);
        assert!(!again.enabled);
        assert_eq!(service.list().await.expect("list").len(), 1);

        assert!(service.get(lib.id.clone()).await.is_ok());
        service.delete(lib.id.clone()).await.expect("delete");
        assert!(matches!(
            service.get(lib.id).await.expect_err("gone"),
            ScheduleError::NotFound(_)
        ));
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
        let service = ScheduleService::new(db.pool.clone())
            .with_write_actor(db.handle.clone())
            .with_events(bus);

        service
            .upsert(lib.id.clone(), 60, true)
            .await
            .expect("upsert");
        assert_eq!(capture.names.lock().unwrap().len(), 1);
        service.delete(lib.id).await.expect("delete");
        assert_eq!(capture.names.lock().unwrap().len(), 2);
    }
}
