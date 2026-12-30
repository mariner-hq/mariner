//! Scheduler + job-catalog tests.

use super::builtins::{db_maintenance_job, restore_cleanup_job, session_cleanup_job};
use super::engine::{next_daily, validate_schedule};
use super::{SchedulerService, next_run_after};
use crate::ScheduledTaskId;
use crate::services::backup::RestoreCleanup;
use crate::services::ops::jobs::{
    CancelToken, ExecutorRegistry, Job, JobContext, JobError, JobExecutor, JobOrigin, JobOutcome,
    ProgressReporter,
};
use crate::services::{AuthService, DbMaintenance};
use crate::test_support::{now_secs, seed_user, test_db};
use mariner_db::models::scheduled_task::{self, ScheduleSpec};
use mariner_db::models::session::{self, NewSession};
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Semaphore;

#[tokio::test]
async fn restore_cleanup_leaves_authorizations_and_recovery_evidence_alone() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let state = dir.join("movie.db.restore");
    std::fs::create_dir(&state).unwrap();
    let token = uuid::Uuid::new_v4();
    let claim = state.join(format!("restore.consumed.{token}"));
    std::fs::write(&claim, "spent").unwrap();
    let keep = [
        "movie.db.restore/pending",
        "movie.db.restore/request",
        "restore.quarantined.legacy",
        "movie.db",
        "movie.db-wal",
        "movie.db-wal.restore-old",
        "movie.db.restore/restore.consumed.unknown",
    ];
    for file in keep {
        std::fs::write(dir.join(file), "keep").unwrap();
    }
    let task = restore_cleanup_job(RestoreCleanup::new(dir.join("movie.db")));
    let stage = dir.join(format!("movie.db.restore.{token}.tmp"));
    std::fs::create_dir(&stage).unwrap();
    assert!(task.run(ctx(0)).await.is_err());
    assert!(claim.exists());
    std::fs::remove_dir(&stage).unwrap();
    task.run(ctx(0)).await.unwrap();
    task.run(ctx(1)).await.unwrap();
    assert!(!claim.exists());
    for file in keep {
        assert_eq!(std::fs::read(dir.join(file)).unwrap(), b"keep");
    }
}

#[tokio::test]
async fn restore_cleanup_is_seeded_once_and_stays_disabled_after_restart() {
    let db = test_db().await;
    let scheduler = || {
        let job = restore_cleanup_job(RestoreCleanup::new(db.db_path()));
        SchedulerService::new(db.pool.clone(), ExecutorRegistry::from_jobs(vec![job]))
            .with_write_actor(db.handle.clone())
    };
    let service = scheduler();
    service.ensure_seeded().await.unwrap();
    let task = service.list().await.unwrap().pop().unwrap();
    assert_eq!(task.kind, "cleanup_restore");
    assert_eq!(
        serde_json::from_str::<ScheduleSpec>(&task.schedule).unwrap(),
        ScheduleSpec::Interval { seconds: 1800 }
    );
    scheduled_task::update_schedule(&db.handle, &task.id, &task.schedule, false, 0, now_secs())
        .await
        .unwrap();
    let restarted = scheduler();
    restarted.ensure_seeded().await.unwrap();
    let tasks = restarted.list().await.unwrap();
    assert_eq!(tasks.len(), 1);
    assert!(!tasks[0].enabled);
}

fn ctx(now: i64) -> JobContext {
    JobContext {
        origin: JobOrigin::Scheduled(ScheduledTaskId::new()),
        subject: None,
        config: serde_json::Value::Null,
        now,
        progress: ProgressReporter::noop(),
        cancel: CancelToken::new(),
    }
}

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

#[test]
fn validate_rejects_out_of_range_clock_values() {
    assert!(
        validate_schedule(
            "stub",
            &ScheduleSpec::Daily {
                hour: 24,
                minute: 0
            }
        )
        .is_err()
    );
    assert!(
        validate_schedule(
            "stub",
            &ScheduleSpec::Weekly {
                weekday: 7,
                hour: 0,
                minute: 0
            }
        )
        .is_err()
    );
    assert!(validate_schedule("stub", &ScheduleSpec::Daily { hour: 4, minute: 0 }).is_ok());
    assert!(validate_schedule("stub", &ScheduleSpec::Interval { seconds: 30 }).is_err());
}

#[tokio::test]
async fn job_descriptor_exposes_metadata_and_runs() {
    let job = Job::new("example", "Example")
        .interval(120)
        .on(|_| async {
            Ok(JobOutcome {
                summary: Some("ran".to_owned()),
            })
        })
        .executor();

    assert_eq!(job.kind(), "example");
    assert_eq!(job.label(), "Example");
    assert!(!job.requires_subject());
    assert_eq!(
        job.default_spec(),
        Some(ScheduleSpec::Interval { seconds: 120 })
    );
    let outcome = job.run(ctx(0)).await.expect("run");
    assert_eq!(outcome.summary.as_deref(), Some("ran"));
}

#[tokio::test]
async fn job_without_a_handler_errors_instead_of_silently_succeeding() {
    // A job registered without `.on()` is a bug, not a no-op.
    let job = Job::new("noop", "No handler").interval(60).executor();
    let err = job.run(ctx(0)).await.expect_err("must error");
    assert!(err.to_string().contains("no handler"), "got: {err}");
}

#[tokio::test]
async fn session_cleanup_removes_only_expired_sessions() {
    let db = test_db().await;
    let user = seed_user(&db.handle, "viewer", false).await;
    let now = now_secs();

    session::insert(
        &db.handle,
        &NewSession {
            id: crate::SessionId::new(),
            token: "expired".to_owned(),
            user_id: user.id.clone(),
            created_at: now - 100,
            expires_at: now - 1,
        },
    )
    .await
    .expect("expired session");
    session::insert(
        &db.handle,
        &NewSession {
            id: crate::SessionId::new(),
            token: "live".to_owned(),
            user_id: user.id,
            created_at: now,
            expires_at: now + 3600,
        },
    )
    .await
    .expect("live session");

    let auth = AuthService::new(db.pool.clone()).with_write_actor(db.handle.clone());
    let outcome = session_cleanup_job(auth).run(ctx(now)).await.expect("run");
    assert_eq!(
        outcome.summary.as_deref(),
        Some("removed 1 expired sessions")
    );

    assert!(
        session::find_by_token(&db.pool, "expired")
            .await
            .expect("find expired")
            .is_none()
    );
    assert!(
        session::find_by_token(&db.pool, "live")
            .await
            .expect("find live")
            .is_some()
    );
}

#[tokio::test]
async fn db_maintenance_job_runs() {
    let db = test_db().await;
    let outcome = db_maintenance_job(DbMaintenance::new(db.handle.clone()))
        .run(ctx(now_secs()))
        .await
        .expect("run");
    assert_eq!(
        outcome.summary.as_deref(),
        Some("optimized query-planner stats")
    );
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
    let db = test_db().await;
    let mut registry = ExecutorRegistry::new();
    registry.register(Arc::new(StubExecutor { kind: "stub" }));
    let service =
        SchedulerService::new(db.pool.clone(), registry).with_write_actor(db.handle.clone());

    service.ensure_seeded().await.expect("seed");
    service.ensure_seeded().await.expect("seed again");
    assert_eq!(service.list().await.unwrap().len(), 1, "seeded once");

    // Not due yet.
    let now = now_secs();
    assert_eq!(service.tick(now).await.unwrap(), 0);

    // Force due.
    let task = service.list().await.unwrap().pop().unwrap();
    scheduled_task::update_schedule(&db.handle, &task.id, &task.schedule, true, now - 1, now - 1)
        .await
        .unwrap();
    assert_eq!(service.tick(now).await.unwrap(), 1);

    // `tick` dispatches asynchronously, so poll until the spawned run records.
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

/// An executor that blocks until released, so both dispatch slots can be held.
struct BlockingExecutor {
    kind: &'static str,
    started: Arc<AtomicUsize>,
    gate: Arc<Semaphore>,
    runs: Arc<Mutex<HashMap<String, usize>>>,
}

#[async_trait::async_trait]
impl JobExecutor for BlockingExecutor {
    fn kind(&self) -> &'static str {
        self.kind
    }

    fn label(&self) -> &'static str {
        "blocking"
    }

    async fn run(&self, ctx: JobContext) -> Result<JobOutcome, JobError> {
        let subject = ctx.subject.clone().unwrap_or_default();
        *self.runs.lock().unwrap().entry(subject).or_default() += 1;
        self.started.fetch_add(1, Ordering::SeqCst);
        let _permit = self.gate.acquire().await.expect("gate open");
        Ok(JobOutcome::default())
    }
}

async fn wait_for_starts(started: &AtomicUsize, target: usize) {
    for _ in 0..200 {
        if started.load(Ordering::SeqCst) >= target {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("timed out waiting for {target} job starts");
}

/// Wait until every task records its run, so teardown never races a spawn.
async fn wait_for_all_statuses(service: &SchedulerService) {
    for _ in 0..200 {
        let tasks = service.list().await.expect("list tasks");
        if tasks.iter().all(|task| task.last_status.is_some()) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("timed out waiting for run records");
}

#[tokio::test]
async fn saturated_tick_does_not_duplicate_due_tasks() {
    let db = test_db().await;
    let started = Arc::new(AtomicUsize::new(0));
    let gate = Arc::new(Semaphore::new(0));
    let runs: Arc<Mutex<HashMap<String, usize>>> = Arc::new(Mutex::new(HashMap::new()));

    let mut registry = ExecutorRegistry::new();
    registry.register(Arc::new(BlockingExecutor {
        kind: "blocking",
        started: started.clone(),
        gate: gate.clone(),
        runs: runs.clone(),
    }));
    let service =
        SchedulerService::new(db.pool.clone(), registry).with_write_actor(db.handle.clone());

    let now = now_secs();
    let spec = ScheduleSpec::Interval { seconds: 60 };
    for subject in ["a", "b", "c"] {
        service
            .create("blocking", Some(subject.to_owned()), &spec, true)
            .await
            .expect("create task");
    }

    let now = now + 70;
    assert_eq!(service.tick(now).await.unwrap(), 2);
    wait_for_starts(&started, 2).await;
    assert_eq!(started.load(Ordering::SeqCst), 2);

    // Both slots are held: the third due task must wait for a later tick, not duplicate.
    assert_eq!(service.tick(now).await.unwrap(), 0);
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(
        started.load(Ordering::SeqCst),
        2,
        "no job may start while the dispatch slots are saturated"
    );

    // Release the first two; a later tick dispatches the third.
    gate.add_permits(2);
    for _ in 0..100 {
        if started.load(Ordering::SeqCst) == 3 {
            break;
        }
        service.tick(now).await.unwrap();
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(started.load(Ordering::SeqCst), 3);
    gate.add_permits(1);
    wait_for_all_statuses(&service).await;
    assert_eq!(
        started.load(Ordering::SeqCst),
        3,
        "no late duplicate may start after all three have been dispatched"
    );

    for _ in 0..100 {
        if runs.lock().unwrap().values().sum::<usize>() == 3 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let runs = runs.lock().unwrap();
    assert_eq!(runs.len(), 3, "all three subjects ran");
    for (subject, count) in runs.iter() {
        assert_eq!(*count, 1, "subject {subject} ran {count} times");
    }
}

#[tokio::test]
async fn running_task_is_not_recounted() {
    let db = test_db().await;
    let started = Arc::new(AtomicUsize::new(0));
    let gate = Arc::new(Semaphore::new(0));
    let runs: Arc<Mutex<HashMap<String, usize>>> = Arc::new(Mutex::new(HashMap::new()));

    let mut registry = ExecutorRegistry::new();
    registry.register(Arc::new(BlockingExecutor {
        kind: "blocking",
        started: started.clone(),
        gate: gate.clone(),
        runs: runs.clone(),
    }));
    let service =
        SchedulerService::new(db.pool.clone(), registry).with_write_actor(db.handle.clone());

    let now = now_secs();
    let spec = ScheduleSpec::Interval { seconds: 60 };
    service
        .create("blocking", Some("solo".to_owned()), &spec, true)
        .await
        .expect("create task");

    let now = now + 70;
    assert_eq!(service.tick(now).await.unwrap(), 1);
    wait_for_starts(&started, 1).await;

    // Still due because `next_run_at` advances after the run; the running guard blocks a re-run.
    assert_eq!(service.tick(now).await.unwrap(), 0);

    gate.add_permits(1);
    wait_for_all_statuses(&service).await;
    assert_eq!(started.load(Ordering::SeqCst), 1);
    let runs = runs.lock().unwrap();
    assert_eq!(runs.get("solo").copied(), Some(1));
}

#[tokio::test]
async fn run_now_ignores_the_schedule_window() {
    let db = test_db().await;
    let started = Arc::new(AtomicUsize::new(0));
    let gate = Arc::new(Semaphore::new(0));
    let runs: Arc<Mutex<HashMap<String, usize>>> = Arc::new(Mutex::new(HashMap::new()));

    let mut registry = ExecutorRegistry::new();
    registry.register(Arc::new(BlockingExecutor {
        kind: "blocking",
        started: started.clone(),
        gate: gate.clone(),
        runs: runs.clone(),
    }));
    let service =
        SchedulerService::new(db.pool.clone(), registry).with_write_actor(db.handle.clone());

    let task = service
        .create(
            "blocking",
            Some("manual".to_owned()),
            &ScheduleSpec::Interval { seconds: 60 },
            true,
        )
        .await
        .expect("create task");

    // The task is not due for a minute; an explicit run must still execute.
    service.run_now(&task.id).await.expect("run now");
    wait_for_starts(&started, 1).await;
    gate.add_permits(1);
    wait_for_all_statuses(&service).await;

    assert_eq!(started.load(Ordering::SeqCst), 1);
    let runs = runs.lock().unwrap();
    assert_eq!(runs.get("manual").copied(), Some(1));
}

#[tokio::test]
async fn run_now_respects_the_dispatch_cap() {
    let db = test_db().await;
    let started = Arc::new(AtomicUsize::new(0));
    let gate = Arc::new(Semaphore::new(0));
    let runs: Arc<Mutex<HashMap<String, usize>>> = Arc::new(Mutex::new(HashMap::new()));

    let mut registry = ExecutorRegistry::new();
    registry.register(Arc::new(BlockingExecutor {
        kind: "blocking",
        started: started.clone(),
        gate: gate.clone(),
        runs: runs.clone(),
    }));
    let service = SchedulerService::new(db.pool.clone(), registry)
        .with_write_actor(db.handle.clone())
        .with_max_concurrent_jobs(1);

    let spec = ScheduleSpec::Interval { seconds: 60 };
    let first = service
        .create("blocking", Some("first".to_owned()), &spec, true)
        .await
        .expect("create first");
    let second = service
        .create("blocking", Some("second".to_owned()), &spec, true)
        .await
        .expect("create second");

    service.run_now(&first.id).await.expect("run first");
    wait_for_starts(&started, 1).await;
    assert_eq!(started.load(Ordering::SeqCst), 1);

    // The only dispatch slot is held: the second manual run must queue.
    service.run_now(&second.id).await.expect("run second");
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(
        started.load(Ordering::SeqCst),
        1,
        "a second manual run must wait for a free dispatch slot"
    );

    gate.add_permits(1);
    wait_for_starts(&started, 2).await;
    assert_eq!(started.load(Ordering::SeqCst), 2);

    gate.add_permits(1);
    wait_for_all_statuses(&service).await;

    let runs = runs.lock().unwrap();
    assert_eq!(runs.get("first").copied(), Some(1));
    assert_eq!(runs.get("second").copied(), Some(1));
}
