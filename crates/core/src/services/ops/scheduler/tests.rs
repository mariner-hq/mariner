//! Scheduler + job-catalog tests.

use super::builtins::{db_maintenance_job, session_cleanup_job};
use super::engine::{next_daily, validate_schedule};
use super::{
    next_run_after, ExecutorRegistry, Job, JobContext, JobError, JobExecutor, JobOutcome,
    SchedulerService,
};
use crate::services::{AuthService, DbMaintenance};
use crate::test_support::{now_secs, seed_user, test_db};
use crate::ScheduledTaskId;
use mariner_db::models::scheduled_task::{self, ScheduleSpec};
use mariner_db::models::session::{self, NewSession};
use std::sync::Arc;

fn ctx(now: i64) -> JobContext {
    JobContext {
        task_id: ScheduledTaskId::new(),
        subject: None,
        config: serde_json::Value::Null,
        now,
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
    assert!(validate_schedule(
        "stub",
        &ScheduleSpec::Daily {
            hour: 24,
            minute: 0
        }
    )
    .is_err());
    assert!(validate_schedule(
        "stub",
        &ScheduleSpec::Weekly {
            weekday: 7,
            hour: 0,
            minute: 0
        }
    )
    .is_err());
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

    assert!(session::find_by_token(&db.pool, "expired")
        .await
        .expect("find expired")
        .is_none());
    assert!(session::find_by_token(&db.pool, "live")
        .await
        .expect("find live")
        .is_some());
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
