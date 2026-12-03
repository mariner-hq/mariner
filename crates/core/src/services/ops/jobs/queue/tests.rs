//! Queue engine tests: dispatch, concurrency, cancellation, retries, timeouts,
//! boot recovery, panic containment and shutdown.

use super::{EnqueueOutcome, EnqueueRequest, QueueConfig, QueueError, QueueService};
use crate::events::{
    DomainEvent, EventAudience, EventBus, EventSubscriber, JobProgressSnapshot, JobUpdated,
};
use crate::services::ops::jobs::{
    ExecutorRegistry, Job, JobError, JobExecutor, JobOutcome, JobProgressUpdate, QueuePolicy,
};
use crate::test_support::{TestDb, now_secs, test_db};
use crate::{JobId, JobStatus, ProgressUnit, WaitingReason};
use mariner_db::models::job::{self as job_repo, Job as JobRow, NewJob};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Semaphore;

/// A fast retry cadence keeps the retry test off the 30 s production default.
fn config() -> QueueConfig {
    QueueConfig {
        max_concurrent: 4,
        retry_base_seconds: 0,
    }
}

fn registry(jobs: Vec<Arc<dyn JobExecutor>>) -> ExecutorRegistry {
    ExecutorRegistry::from_jobs(jobs)
}

async fn service_with(jobs: Vec<Arc<dyn JobExecutor>>) -> (QueueService, TestDb) {
    let db = test_db().await;
    let service = QueueService::new(db.pool.clone(), registry(jobs))
        .with_write_actor(db.handle.clone())
        .with_config(config());
    (service, db)
}

/// Poll until `predicate` holds, or fail with the job's last known state.
async fn wait_until(
    service: &QueueService,
    id: &JobId,
    predicate: impl Fn(&JobRow) -> bool,
) -> JobRow {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        let job = service.get(id).await.expect("job is readable");
        if predicate(&job) {
            return job;
        }
        if std::time::Instant::now() > deadline {
            panic!("job {id} never satisfied the predicate; last state {job:?}");
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

async fn wait_for_status(service: &QueueService, id: &JobId, status: JobStatus) -> JobRow {
    wait_until(service, id, |job| job.status == status).await
}

#[derive(Clone, Default)]
struct JobEventRecorder {
    seen: Arc<Mutex<Vec<(JobUpdated, EventAudience)>>>,
}

impl JobEventRecorder {
    fn snapshot(&self) -> Vec<(JobUpdated, EventAudience)> {
        self.seen
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }
}

#[async_trait::async_trait]
impl EventSubscriber for JobEventRecorder {
    fn interested_in(&self, event: &dyn DomainEvent) -> bool {
        event.event_name() == JobUpdated::EVENT_NAME
    }

    async fn handle(&self, event: &dyn DomainEvent) {
        let audience = event.audience();
        let job = event
            .as_any()
            .downcast_ref::<JobUpdated>()
            .expect("recorder only asks for JobUpdated")
            .clone();
        self.seen
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push((job, audience));
    }
}

#[tokio::test]
async fn publishes_job_updated_on_create_progress_and_terminal() {
    let reporting = Job::new("test_progress", "Progress")
        .queue(QueuePolicy::new())
        .on(|ctx| async move {
            ctx.progress
                .report(JobProgressUpdate {
                    done: 5,
                    total: Some(10),
                    unit: ProgressUnit::Items,
                    rate: Some(2.0),
                })
                .await;
            Ok(JobOutcome::default())
        })
        .executor();

    let db = test_db().await;
    let mut bus = EventBus::new();
    let recorder = JobEventRecorder::default();
    bus.subscribe(recorder.clone());
    let service = QueueService::new(db.pool.clone(), registry(vec![reporting]))
        .with_write_actor(db.handle.clone())
        .with_events(bus)
        .with_config(config());
    service.start().await.expect("start");

    let id = service
        .enqueue(EnqueueRequest::new("test_progress"))
        .await
        .expect("enqueue")
        .job()
        .id
        .clone();

    // The status write lands before the terminal event is published, so poll
    // the recorder rather than the row.
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    let events = loop {
        let events = recorder.snapshot();
        if events
            .iter()
            .any(|(event, _)| event.status == JobStatus::Succeeded)
        {
            break events;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "terminal job.updated never arrived; saw {events:?}"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    };

    assert!(
        events
            .iter()
            .all(|(_, audience)| *audience == EventAudience::Admin),
        "every job.updated is admin-audience"
    );
    assert!(
        events.iter().all(|(event, _)| event.job_id == id),
        "every event names the job"
    );
    assert!(
        events
            .iter()
            .all(|(event, _)| event.kind == "test_progress"),
        "the catalog kind rides along, never a subject title"
    );

    let queued = events
        .iter()
        .find(|(event, _)| event.status == JobStatus::Queued)
        .expect("enqueue publishes a queued event");
    assert_eq!(queued.0.waiting_reason, None);

    let progress = events
        .iter()
        .find(|(event, _)| event.progress.is_some())
        .expect("progress publishes a snapshot");
    assert_eq!(progress.0.status, JobStatus::Running);
    assert_eq!(
        progress.0.progress,
        Some(JobProgressSnapshot {
            done: 5,
            total: Some(10),
            unit: ProgressUnit::Items,
            rate: Some(2.0),
        })
    );

    let terminal = events
        .iter()
        .find(|(event, _)| event.status == JobStatus::Succeeded)
        .expect("terminal verdict publishes");
    assert_eq!(terminal.0.attempts, 1);
    service.shutdown().await;
}

#[tokio::test]
async fn queued_job_runs_and_records_history() {
    let seen: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let seen_handler = seen.clone();
    let echo = Job::new("test_echo", "Echo")
        .queue(QueuePolicy::new())
        .on(move |ctx| {
            let seen = seen_handler.clone();
            async move {
                seen.lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .push(ctx.subject.clone().unwrap_or_default());
                Ok(JobOutcome {
                    summary: Some("done".to_owned()),
                })
            }
        })
        .executor();

    let (service, _db) = service_with(vec![echo]).await;
    service.start().await.expect("start");

    let outcome = service
        .enqueue(EnqueueRequest::new("test_echo").subject(Some("library-1".to_owned())))
        .await
        .expect("enqueue");
    assert!(outcome.is_created(), "a fresh key creates a job");
    let id = outcome.job().id.clone();

    let done = wait_for_status(&service, &id, JobStatus::Succeeded).await;
    assert_eq!(done.attempts, 1, "one verdict-producing attempt");
    assert_eq!(done.interruptions, 0);
    assert_eq!(
        seen.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone(),
        vec!["library-1".to_owned()]
    );

    // The verdict is persisted before the attempt-history row, so the
    // succeeded status can land first under load; poll for the row.
    let mut runs = service.runs(&id, 10).await.expect("runs");
    for _ in 0..100 {
        if !runs.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
        runs = service.runs(&id, 10).await.expect("runs");
    }
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].status, "succeeded");
    assert_eq!(runs[0].summary.as_deref(), Some("done"));
    service.shutdown().await;
}

#[tokio::test]
async fn dedupe_returns_the_active_job() {
    // No dispatcher is started: the first job stays queued, so the second
    // enqueue must coalesce instead of creating a duplicate.
    let echo = Job::new("test_echo", "Echo")
        .queue(QueuePolicy::new())
        .on(|_| async { Ok(JobOutcome::default()) })
        .executor();
    let (service, _db) = service_with(vec![echo]).await;

    let request = EnqueueRequest::new("test_echo").dedupe_key(Some("k1".to_owned()));
    let first = service.enqueue(request.clone()).await.expect("first");
    let second = service.enqueue(request).await.expect("second");

    assert!(first.is_created());
    assert!(
        matches!(second, EnqueueOutcome::Existing(_)),
        "an active duplicate coalesces"
    );
    assert_eq!(first.job().id, second.job().id);
    let (rows, total) = service
        .list(job_repo::JobFilter::default())
        .await
        .expect("list");
    assert_eq!(rows.len(), 1);
    assert_eq!(total, 1);
}

#[tokio::test]
async fn per_kind_concurrency_is_respected() {
    let permits: Arc<Semaphore> = Arc::new(Semaphore::new(0));
    let active = Arc::new(AtomicUsize::new(0));
    let peak = Arc::new(AtomicUsize::new(0));
    let (permits_handler, active_handler, peak_handler) =
        (permits.clone(), active.clone(), peak.clone());
    let slow = Job::new("test_slow", "Slow")
        .queue(QueuePolicy::new().with_concurrency(1))
        .on(move |_| {
            let permits = permits_handler.clone();
            let active = active_handler.clone();
            let peak = peak_handler.clone();
            async move {
                let now_active = active.fetch_add(1, Ordering::SeqCst) + 1;
                peak.fetch_max(now_active, Ordering::SeqCst);
                let permit = permits
                    .acquire()
                    .await
                    .map_err(|_| JobError::new("permit pool closed"))?;
                permit.forget();
                active.fetch_sub(1, Ordering::SeqCst);
                Ok(JobOutcome::default())
            }
        })
        .executor();

    let (service, _db) = service_with(vec![slow]).await;
    service.start().await.expect("start");
    let first = service
        .enqueue(EnqueueRequest::new("test_slow"))
        .await
        .expect("first")
        .job()
        .id
        .clone();
    let second = service
        .enqueue(EnqueueRequest::new("test_slow"))
        .await
        .expect("second")
        .job()
        .id
        .clone();

    // Wait for the dispatcher to start the first worker (instrumented builds
    // are slow; a fixed sleep would be flaky).
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while active.load(Ordering::SeqCst) == 0 && std::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(
        peak.load(Ordering::SeqCst),
        1,
        "concurrency = 1 must serialize"
    );
    assert_eq!(
        service.get(&second).await.expect("read").status,
        JobStatus::Queued
    );

    permits.add_permits(2);
    wait_for_status(&service, &first, JobStatus::Succeeded).await;
    wait_for_status(&service, &second, JobStatus::Succeeded).await;
    assert_eq!(
        peak.load(Ordering::SeqCst),
        1,
        "never more than one at once"
    );
    service.shutdown().await;
}

#[tokio::test]
async fn cancelling_a_running_job_records_cancelled() {
    let blocking = Job::new("test_blocking", "Blocking")
        .queue(QueuePolicy::new())
        .on(|ctx| async move {
            ctx.cancel.cancelled().await;
            Ok(JobOutcome::default())
        })
        .executor();

    let (service, _db) = service_with(vec![blocking]).await;
    service.start().await.expect("start");
    let id = service
        .enqueue(EnqueueRequest::new("test_blocking"))
        .await
        .expect("enqueue")
        .job()
        .id
        .clone();
    wait_for_status(&service, &id, JobStatus::Running).await;

    let cancelled = service.cancel(&id, None, true).await.expect("cancel");
    assert!(
        matches!(cancelled.status, JobStatus::Running | JobStatus::Cancelled),
        "a cancel is either pending or already recorded, never lost"
    );
    let final_state = wait_for_status(&service, &id, JobStatus::Cancelled).await;
    assert!(
        final_state.cancel_requested,
        "the stop request is persisted"
    );

    // The verdict is persisted before the attempt-history row; poll briefly.
    let mut runs = Vec::new();
    for _ in 0..100 {
        runs = service.runs(&id, 10).await.expect("runs");
        if !runs.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(
        runs.first().map(|run| run.status.as_str()),
        Some("cancelled")
    );
    service.shutdown().await;
}

#[tokio::test]
async fn cancelling_a_queued_job_is_immediate() {
    let blocking = Job::new("test_blocking", "Blocking")
        .queue(QueuePolicy::new().with_concurrency(1))
        .on(|ctx| async move {
            ctx.cancel.cancelled().await;
            Ok(JobOutcome::default())
        })
        .executor();
    let (service, _db) = service_with(vec![blocking]).await;
    service.start().await.expect("start");

    let running = service
        .enqueue(EnqueueRequest::new("test_blocking"))
        .await
        .expect("first")
        .job()
        .id
        .clone();
    wait_for_status(&service, &running, JobStatus::Running).await;

    let queued = service
        .enqueue(EnqueueRequest::new("test_blocking"))
        .await
        .expect("second")
        .job()
        .id
        .clone();
    let cancelled = service
        .cancel(&queued, None, true)
        .await
        .expect("cancel queued");
    assert_eq!(cancelled.status, JobStatus::Cancelled);

    service
        .cancel(&running, None, true)
        .await
        .expect("stop the first");
    wait_for_status(&service, &running, JobStatus::Cancelled).await;
    service.shutdown().await;
}

#[tokio::test]
async fn a_failed_job_retries_and_succeeds() {
    let calls = Arc::new(AtomicUsize::new(0));
    let calls_handler = calls.clone();
    let flaky = Job::new("test_flaky", "Flaky")
        .queue(QueuePolicy::new().with_max_attempts(2))
        .on(move |_| {
            let calls = calls_handler.clone();
            async move {
                let attempt = calls.fetch_add(1, Ordering::SeqCst) + 1;
                if attempt == 1 {
                    Err(JobError::new("transient failure"))
                } else {
                    Ok(JobOutcome::default())
                }
            }
        })
        .executor();

    let (service, _db) = service_with(vec![flaky]).await;
    service.start().await.expect("start");
    let id = service
        .enqueue(EnqueueRequest::new("test_flaky"))
        .await
        .expect("enqueue")
        .job()
        .id
        .clone();

    let done = wait_for_status(&service, &id, JobStatus::Succeeded).await;
    assert_eq!(done.attempts, 2, "the retry consumed the second budget");
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    let runs = service.runs(&id, 10).await.expect("runs");
    assert_eq!(runs.len(), 2);
    let attempts: Vec<i64> = runs.iter().map(|run| run.attempt).collect();
    assert_eq!(attempts, [2, 1], "attempt history is newest-first");
    let statuses: Vec<&str> = runs.iter().map(|run| run.status.as_str()).collect();
    assert_eq!(statuses, ["succeeded", "failed"], "newest first");
    service.shutdown().await;
}

#[tokio::test]
async fn a_run_that_exceeds_its_timeout_fails() {
    let hang = Job::new("test_hang", "Hang")
        .queue(QueuePolicy::new().with_timeout_seconds(1))
        .on(|_| async {
            tokio::time::sleep(Duration::from_secs(30)).await;
            Ok(JobOutcome::default())
        })
        .executor();
    let (service, _db) = service_with(vec![hang]).await;
    service.start().await.expect("start");
    let id = service
        .enqueue(EnqueueRequest::new("test_hang"))
        .await
        .expect("enqueue")
        .job()
        .id
        .clone();

    let failed = wait_for_status(&service, &id, JobStatus::Failed).await;
    assert!(
        failed.error.as_deref().unwrap_or("").contains("timed out"),
        "got {:?}",
        failed.error
    );
    service.shutdown().await;
}

#[tokio::test]
async fn boot_recovery_requeues_an_interrupted_run() {
    let echo = Job::new("test_echo", "Echo")
        .queue(QueuePolicy::new())
        .on(|_| async { Ok(JobOutcome::default()) })
        .executor();
    let (service, db) = service_with(vec![echo]).await;

    // Simulate a process that died mid-run: the row is `running` with one
    // attempt already counted, and no handler exists.
    let now = now_secs();
    let crashed = job_repo::insert(
        &db.handle,
        &NewJob {
            id: JobId::new(),
            kind: "test_echo".to_owned(),
            subject: None,
            config: "{}".to_owned(),
            priority: 0,
            available_at: now,
            max_attempts: 0,
            max_interruptions: 2,
            dedupe_key: None,
            owner_user_id: None,
            created_at: now,
        },
    )
    .await
    .expect("insert");
    job_repo::claim_next(&db.pool, &db.handle, &["test_echo"], now)
        .await
        .expect("claim")
        .expect("claimed");

    let recovery = service.start().await.expect("start");
    assert_eq!(
        recovery.requeued, 1,
        "the interrupted row is reported as requeued"
    );
    assert_eq!(recovery.failed, 0);
    assert_eq!(recovery.cancelled, 0);
    let done = wait_for_status(&service, &crashed.id, JobStatus::Succeeded).await;
    assert_eq!(done.interruptions, 1, "the lost claim is an interruption");
    assert_eq!(
        done.attempts, 1,
        "only the successful rerun counts as a verdict"
    );
    let runs = service.runs(&crashed.id, 10).await.expect("runs");
    let statuses: Vec<&str> = runs.iter().map(|run| run.status.as_str()).collect();
    assert_eq!(statuses, ["succeeded", "interrupted"]);
    service.shutdown().await;
}

#[tokio::test]
async fn a_panicking_handler_fails_the_job_without_killing_the_queue() {
    let explode = Job::new("test_explode", "Explode")
        .queue(QueuePolicy::new())
        .on(|_| async { panic!("boom") })
        .executor();
    let echo = Job::new("test_echo", "Echo")
        .queue(QueuePolicy::new())
        .on(|_| async { Ok(JobOutcome::default()) })
        .executor();
    let (service, _db) = service_with(vec![explode, echo]).await;
    service.start().await.expect("start");

    let panicked = service
        .enqueue(EnqueueRequest::new("test_explode"))
        .await
        .expect("enqueue panicking")
        .job()
        .id
        .clone();
    let healthy = service
        .enqueue(EnqueueRequest::new("test_echo"))
        .await
        .expect("enqueue healthy")
        .job()
        .id
        .clone();

    let failed = wait_for_status(&service, &panicked, JobStatus::Failed).await;
    assert!(
        failed.error.as_deref().unwrap_or("").contains("panicked"),
        "got {:?}",
        failed.error
    );
    wait_for_status(&service, &healthy, JobStatus::Succeeded).await;
    service.shutdown().await;
}

#[tokio::test]
async fn shutdown_requeues_running_work_instead_of_failing_it() {
    let blocking = Job::new("test_blocking", "Blocking")
        .queue(QueuePolicy::new())
        .on(|ctx| async move {
            ctx.cancel.cancelled().await;
            Ok(JobOutcome::default())
        })
        .executor();
    let (service, _db) = service_with(vec![blocking]).await;
    service.start().await.expect("start");
    let id = service
        .enqueue(EnqueueRequest::new("test_blocking"))
        .await
        .expect("enqueue")
        .job()
        .id
        .clone();
    wait_for_status(&service, &id, JobStatus::Running).await;

    service.shutdown().await;
    let requeued = wait_for_status(&service, &id, JobStatus::Queued).await;
    assert_eq!(requeued.interruptions, 1);
    assert_eq!(
        requeued.attempts, 0,
        "a deploy interruption is not a verdict"
    );
}

#[tokio::test]
async fn politeness_parks_without_holding_a_slot() {
    let echo = Job::new("test_polite", "Polite")
        .queue(QueuePolicy::new().with_politeness(600))
        .on(|_| async { Ok(JobOutcome::default()) })
        .executor();
    let (service, _db) = service_with(vec![echo]).await;
    service.set_politeness(Arc::new(|_job| true));
    service.start().await.expect("start");

    let id = service
        .enqueue(EnqueueRequest::new("test_polite"))
        .await
        .expect("enqueue")
        .job()
        .id
        .clone();
    let parked = wait_until(&service, &id, |job| job.waiting_reason.is_some()).await;
    assert_eq!(
        parked.status,
        JobStatus::Queued,
        "parked work is not claimed"
    );
    assert_eq!(parked.waiting_reason, Some(WaitingReason::PlaybackActive));
    service.shutdown().await;
}

#[tokio::test]
async fn unknown_and_non_queueable_kinds_are_rejected() {
    let scheduled_only = Job::new("test_scheduled", "Scheduled only")
        .interval(3600)
        .on(|_| async { Ok(JobOutcome::default()) })
        .executor();
    let (service, _db) = service_with(vec![scheduled_only]).await;

    assert!(matches!(
        service.enqueue(EnqueueRequest::new("nope")).await,
        Err(QueueError::UnknownKind(_))
    ));
    assert!(matches!(
        service.enqueue(EnqueueRequest::new("test_scheduled")).await,
        Err(QueueError::NotQueueable(_))
    ));
}

#[tokio::test]
async fn retry_is_only_allowed_for_failed_or_cancelled_jobs() {
    let echo = Job::new("test_echo", "Echo")
        .queue(QueuePolicy::new())
        .on(|_| async { Ok(JobOutcome::default()) })
        .executor();
    let (service, _db) = service_with(vec![echo]).await;
    let id = service
        .enqueue(EnqueueRequest::new("test_echo"))
        .await
        .expect("enqueue")
        .job()
        .id
        .clone();

    // Queued jobs are cancel-only.
    assert!(matches!(
        service.retry(&id, None, true).await,
        Err(QueueError::NotRetryable(JobStatus::Queued))
    ));

    // Cancelled jobs are retryable and come back as a fresh queued row.
    service.cancel(&id, None, true).await.expect("cancel");
    let retried = service.retry(&id, None, true).await.expect("retry");
    assert_eq!(retried.status, JobStatus::Queued);
    assert_eq!(retried.attempts, 0);
    assert_eq!(retried.id, id, "the same row is reused");
}

#[tokio::test]
async fn politeness_gate_can_exempt_the_watched_row() {
    let ran: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let ran_handler = ran.clone();
    let polite = Job::new("test_polite_subject", "Polite subject")
        .queue(QueuePolicy::new().with_concurrency(1).with_politeness(0))
        .on(move |ctx| {
            let ran = ran_handler.clone();
            async move {
                ran.lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .push(ctx.subject.clone().unwrap_or_default());
                Ok(JobOutcome::default())
            }
        })
        .executor();

    let (service, _db) = service_with(vec![polite]).await;
    // Defer everything except the watched subject.
    service.set_politeness(Arc::new(|job| job.subject.as_deref() != Some("watched")));
    service.start().await.expect("start");

    // Background work is queued first at the default priority…
    let background = service
        .enqueue(EnqueueRequest::new("test_polite_subject").subject(Some("background".to_owned())))
        .await
        .expect("background")
        .job()
        .id
        .clone();
    let parked = wait_until(&service, &background, |job| job.waiting_reason.is_some()).await;
    assert_eq!(parked.status, JobStatus::Queued);

    // …and the watched subject is exempt and runs immediately.
    let mut watched =
        EnqueueRequest::new("test_polite_subject").subject(Some("watched".to_owned()));
    watched.priority_override = Some(crate::services::WATCHED_PRIORITY);
    let watched_id = service
        .enqueue(watched)
        .await
        .expect("watched")
        .job()
        .id
        .clone();
    wait_for_status(&service, &watched_id, JobStatus::Succeeded).await;

    assert_eq!(
        ran.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone(),
        vec!["watched".to_owned()]
    );
    assert_eq!(
        service.get(&background).await.expect("background").status,
        JobStatus::Queued,
        "non-watched work stays parked"
    );
    service.shutdown().await;
}
