//! The queue engine: enqueue, claim, dispatch, progress, cancellation and
//! boot recovery.
//!
//! The queue is **event-driven**: the dispatcher sleeps on a notification plus
//! a computed next-availability instant, so an idle server performs no queue
//! database work at all. The `jobs` table is the source of truth; the in-memory
//! signal and per-kind counters are caches rebuilt from it at boot.

use super::super::{
    CancelToken, ExecutorRegistry, JobContext, JobError, JobKindInfo, JobOrigin, ProgressReporter,
    QueuePolicy, RecoverPolicy,
};
use crate::events::{EventBus, JobUpdated};
use crate::{JobId, JobStatus, UserId, WaitingReason};

use super::notify;
use super::signal::QueueSignal;
use mariner_db::models::error::ModelError;
use mariner_db::models::job::{self, Job as JobRow, NewJobRun};
use mariner_db::write_actor::WriteActorHandle;
use sqlx::SqlitePool;
use std::collections::HashMap;
use std::future::pending;
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use thiserror::Error;
use tokio::sync::Notify;

use futures_util::FutureExt;

use super::run_support::{QueueProgressSink, Verdict, retry_backoff_seconds};

/// Hard ceiling on queued+running jobs, so a runaway caller cannot grow the
/// table without bound. Per-owner quotas are the calling feature's business.
pub(super) const MAX_QUEUED_JOBS: i64 = 1_000;

/// Bounded wait for running handlers to unwind during shutdown.
const SHUTDOWN_GRACE: Duration = Duration::from_secs(10);

/// Bounded wait for a cancelled handler to observe its token and unwind.
///
/// Cancellation is cooperative: a handler that owns a media child needs time
/// to stop it (`SIGTERM`, then a bounded `SIGKILL`/reap). Dropping the handler
/// future immediately would fall back to `kill_on_drop` and leave the child
/// unreaped. Four seconds covers the media stop policy (2 s + 1 s) with
/// margin; a handler that ignores the token is still bounded.
const CANCEL_UNWIND_GRACE: Duration = Duration::from_secs(4);

/// What boot recovery did to rows a previous process left `running`.
///
/// Returned by [`QueueService::start`] so the startup reconciliation report
/// can state how much interrupted work was re-queued instead of leaving it
/// silent. A crash cannot have a live handler, so every `running` row is a
/// crash leftover: it is re-queued (bounded by its interruption policy),
/// failed, or honoured as cancelled.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize)]
pub struct QueueRecoveryReport {
    /// Rows returned to `queued` for another attempt.
    pub requeued: u64,
    /// Rows whose interruption budget was exhausted (terminal failure).
    pub failed: u64,
    /// Rows that had a cancellation requested before the crash.
    pub cancelled: u64,
}

/// Errors from the queue. Mapped to HTTP statuses by the API layer.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum QueueError {
    #[error("job not found: {0}")]
    NotFound(String),

    #[error("unknown job kind: {0}")]
    UnknownKind(String),

    #[error("job kind is not queueable: {0}")]
    NotQueueable(String),

    #[error("the job queue is full")]
    Full,

    #[error("job in state '{0}' cannot be retried")]
    NotRetryable(JobStatus),

    #[error("job payload must be a JSON object")]
    InvalidPayload,

    #[error("a job with this key belongs to another account")]
    OwnerMismatch,

    #[error("database error: {0}")]
    Database(String),

    #[error("write actor not configured")]
    WriteActorNotConfigured,
}

impl From<ModelError> for QueueError {
    fn from(error: ModelError) -> Self {
        match error {
            ModelError::JobNotFound(id) => Self::NotFound(id),
            other => Self::Database(other.to_string()),
        }
    }
}

/// Global queue settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QueueConfig {
    /// Maximum jobs running at once across every kind.
    pub max_concurrent: usize,
    /// First automatic-retry delay; doubles per attempt, capped at one hour.
    pub retry_base_seconds: i64,
}

impl Default for QueueConfig {
    fn default() -> Self {
        Self {
            max_concurrent: 4,
            retry_base_seconds: 30,
        }
    }
}

/// A request to enqueue one-off work.
#[derive(Debug, Clone)]
pub struct EnqueueRequest {
    pub kind: String,
    pub subject: Option<String>,
    /// Handler-owned payload (validated by the handler).
    pub config: serde_json::Value,
    /// When set, overrides the policy priority (the queue's own jobs use the
    /// policy; this exists for operator-initiated runs).
    pub priority_override: Option<i64>,
    /// Coalescing key, unique across active jobs only.
    pub dedupe_key: Option<String>,
    pub owner_user_id: Option<UserId>,
}

impl EnqueueRequest {
    pub fn new(kind: impl Into<String>) -> Self {
        Self {
            kind: kind.into(),
            subject: None,
            config: serde_json::Value::Object(serde_json::Map::new()),
            priority_override: None,
            dedupe_key: None,
            owner_user_id: None,
        }
    }

    pub fn subject(mut self, subject: Option<String>) -> Self {
        self.subject = subject;
        self
    }

    pub fn config(mut self, config: serde_json::Value) -> Self {
        self.config = config;
        self
    }

    pub fn dedupe_key(mut self, key: Option<String>) -> Self {
        self.dedupe_key = key;
        self
    }

    pub fn owner(mut self, owner: Option<UserId>) -> Self {
        self.owner_user_id = owner;
        self
    }
}

/// The result of an enqueue: a fresh job, or the active job it coalesced with.
#[derive(Debug, Clone)]
pub enum EnqueueOutcome {
    Created(JobRow),
    Existing(JobRow),
}

impl EnqueueOutcome {
    pub fn job(&self) -> &JobRow {
        match self {
            Self::Created(job) | Self::Existing(job) => job,
        }
    }

    pub fn is_created(&self) -> bool {
        matches!(self, Self::Created(_))
    }
}

pub(super) struct RunningEntry {
    kind: &'static str,
    pub(super) cancel: CancelToken,
}

/// The politeness predicate: `true` means "defer this job right now".
///
/// The gate receives the candidate row so item-aware kinds (trickplay, marker
/// analysis) can keep generating for the item being watched while deferring
/// everything else. It is evaluated against the next claimable row of each
/// polite kind, so it never holds a worker slot and never scans the queue.
type PolitenessGate = Arc<dyn Fn(&JobRow) -> bool + Send + Sync>;

/// On-demand job engine. Cheap to clone (all state is shared).
#[derive(Clone)]
pub struct QueueService {
    pub(super) pool: SqlitePool,
    pub(super) write_actor: Option<WriteActorHandle>,
    pub(super) registry: ExecutorRegistry,
    pub(super) config: QueueConfig,
    /// Optional domain-event bus. Publishing is best-effort and never feeds
    /// back into queue state; a subscriber cannot change a transition.
    pub(super) events: Option<EventBus>,
    pub(super) signal: Arc<QueueSignal>,
    pub(super) notify: Arc<Notify>,
    stopping: CancelToken,
    shutting_down: Arc<AtomicBool>,
    started: Arc<AtomicBool>,
    pub(super) running: Arc<Mutex<HashMap<JobId, RunningEntry>>>,
    /// kind → instant it started parking.
    pub(super) parked: Arc<Mutex<HashMap<String, Instant>>>,
    politeness: Arc<Mutex<Option<PolitenessGate>>>,
    /// Hard ceiling on queued+running jobs; overridable only in tests.
    pub(super) max_queued_jobs: i64,
}

impl QueueService {
    pub fn new(pool: SqlitePool, registry: ExecutorRegistry) -> Self {
        Self {
            pool,
            write_actor: None,
            registry,
            config: QueueConfig::default(),
            events: None,
            signal: Arc::new(QueueSignal::default()),
            notify: Arc::new(Notify::new()),
            stopping: CancelToken::new(),
            shutting_down: Arc::new(AtomicBool::new(false)),
            started: Arc::new(AtomicBool::new(false)),
            running: Arc::new(Mutex::new(HashMap::new())),
            parked: Arc::new(Mutex::new(HashMap::new())),
            politeness: Arc::new(Mutex::new(None)),
            max_queued_jobs: MAX_QUEUED_JOBS,
        }
    }

    /// Test-only capacity override so partial-enqueue paths can be exercised
    /// with a tiny cap without adding a public config knob.
    #[cfg(any(test, feature = "test-utils"))]
    pub fn with_max_queued_jobs(mut self, max_queued_jobs: i64) -> Self {
        assert!(max_queued_jobs > 0, "max_queued_jobs must be positive");
        self.max_queued_jobs = max_queued_jobs;
        self
    }

    pub fn with_write_actor(mut self, handle: WriteActorHandle) -> Self {
        self.write_actor = Some(handle);
        self
    }

    pub fn with_config(mut self, config: QueueConfig) -> Self {
        self.config = config;
        self
    }

    /// Attach the domain-event bus for admin `job.updated` notifications.
    pub fn with_events(mut self, events: EventBus) -> Self {
        self.events = Some(events);
        self
    }

    /// Publish `job.updated` when a bus is attached. Never awaited under a
    /// queue lock, and the return value is deliberately `()`: a subscriber's
    /// failure cannot roll back or block a queue transition.
    pub(super) async fn emit_job_updated(&self, event: JobUpdated) {
        if let Some(events) = &self.events {
            events.publish(&event).await;
        }
    }

    /// Attach the "defer while playback is live" predicate. Only consulted by
    /// kinds whose policy opts into politeness; it receives the next claimable
    /// row so a kind can exempt specific subjects (the item being watched).
    pub fn set_politeness(&self, gate: PolitenessGate) {
        *self
            .politeness
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(gate);
        // A gate change is an admission signal: re-evaluate now instead of
        // waiting for the parked kind's recheck interval.
        self.notify.notify_one();
    }

    pub(super) fn wa(&self) -> Result<&WriteActorHandle, QueueError> {
        self.write_actor
            .as_ref()
            .ok_or(QueueError::WriteActorNotConfigured)
    }

    pub(super) fn now() -> i64 {
        crate::util::now_secs().unwrap_or(0)
    }

    /// The catalog label for a kind, when it is still registered.
    pub fn label_for(&self, kind: &str) -> Option<&'static str> {
        self.registry.get(kind).map(|executor| executor.label())
    }

    /// Every registered kind with its queue metadata (admin discovery).
    pub fn job_kinds(&self) -> Vec<JobKindInfo> {
        self.registry.kind_infos()
    }

    // ------------------------------------------------------------------
    // Engine lifecycle
    // ------------------------------------------------------------------

    /// Recover interrupted work, then start dispatching. Idempotent.
    ///
    /// Returns what the boot recovery pass did (empty on a second call) so the
    /// binary's startup reconciliation report can account for interrupted
    /// jobs instead of leaving the recovery invisible.
    pub async fn start(&self) -> Result<QueueRecoveryReport, QueueError> {
        if self.started.load(Ordering::SeqCst) {
            return Ok(QueueRecoveryReport::default());
        }
        // Recover before publishing "started": a failed recovery must leave the
        // queue retryable, not silently dead.
        let recovery = self.recover().await?;
        let _ = self.prune_history().await;
        self.started.store(true, Ordering::SeqCst);
        let this = self.clone();
        tokio::spawn(async move { this.run_loop().await });
        let pruner = self.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(3_600)).await;
                if let Err(error) = pruner.prune_history().await {
                    tracing::warn!(error = %error, "queue: history prune failed");
                }
            }
        });
        Ok(recovery)
    }

    /// Retention: terminal jobs older than a week (runs cascade with the job).
    pub async fn prune_history(&self) -> Result<usize, QueueError> {
        let wa = self.wa()?;
        let before = Self::now() - 7 * 86_400;
        Ok(job::prune_terminal(wa, before, 500).await?)
    }

    /// Stop claiming, ask running handlers to stop, and give them a bounded
    /// window to unwind. Shutdown is terminal for this process: the queue is
    /// not restarted in place (the binary exits after draining). Running jobs are requeued as interruptions (bounded by
    /// their policy) so a deploy does not lose work.
    pub async fn shutdown(&self) {
        self.shutting_down.store(true, Ordering::SeqCst);
        self.stopping.cancel();
        self.notify.notify_waiters();
        let tokens: Vec<CancelToken> = self
            .running
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .values()
            .map(|entry| entry.cancel.clone())
            .collect();
        for token in tokens {
            token.cancel();
        }
        let deadline = Instant::now() + SHUTDOWN_GRACE;
        while Instant::now() < deadline
            && !self
                .running
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .is_empty()
        {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }

    /// Boot reconciliation: a `running` row with no live handler was interrupted
    /// by process death. Cancelled rows stay cancelled; the rest requeue or fail
    /// per policy — `attempts` is undone because no verdict was produced.
    async fn recover(&self) -> Result<QueueRecoveryReport, QueueError> {
        let wa = self.wa()?;
        let now = Self::now();
        let mut report = QueueRecoveryReport::default();
        for row in job::find_running(&self.pool).await? {
            let policy = self
                .registry
                .get(&row.kind)
                .and_then(|executor| executor.queue_policy());
            let recover = policy.map(|policy| policy.recover);
            if row.cancel_requested {
                job::finish_interrupted(
                    wa,
                    &row.id,
                    JobStatus::Cancelled,
                    Some("cancelled before restart"),
                    row.attempts.saturating_sub(1),
                    row.interruptions,
                    now,
                )
                .await?;
                let mut event = notify::from_row(&row);
                event.status = JobStatus::Cancelled;
                event.attempts = row.attempts.saturating_sub(1);
                self.emit_job_updated(event).await;
                self.record_run(&row, "cancelled", Some("cancelled before restart"), None)
                    .await;
                report.cancelled += 1;
                continue;
            }
            let can_requeue = matches!(recover, Some(RecoverPolicy::Requeue))
                && row.interruptions < row.max_interruptions;
            if can_requeue {
                job::requeue_after_interruption(
                    wa,
                    &row.id,
                    row.attempts.saturating_sub(1),
                    row.interruptions + 1,
                    now,
                )
                .await?;
                let mut event = notify::from_row(&row);
                event.status = JobStatus::Queued;
                event.attempts = row.attempts.saturating_sub(1);
                event.interruptions = row.interruptions + 1;
                self.emit_job_updated(event).await;
                self.record_run(&row, "interrupted", Some("interrupted by restart"), None)
                    .await;
                report.requeued += 1;
            } else {
                let error = "interrupted by restart";
                job::finish_interrupted(
                    wa,
                    &row.id,
                    JobStatus::Failed,
                    Some(error),
                    row.attempts.saturating_sub(1),
                    row.interruptions + 1,
                    now,
                )
                .await?;
                let mut event = notify::from_row(&row);
                event.status = JobStatus::Failed;
                event.attempts = row.attempts.saturating_sub(1);
                event.interruptions = row.interruptions + 1;
                self.emit_job_updated(event).await;
                self.record_run(&row, "interrupted", Some(error), None)
                    .await;
                report.failed += 1;
            }
        }
        self.refresh_signal().await;
        Ok(report)
    }

    async fn run_loop(self) {
        loop {
            // Register before dispatching: a release/enqueue during the pass
            // leaves a permit for the wait instead of being lost.
            let notified = self.notify.notified();
            tokio::pin!(notified);
            self.dispatch_available().await;
            if self.stopping.is_cancelled() {
                break;
            }
            let queued = self.signal.queued();
            let wake_at = self.signal.next_available_at();
            let now = Self::now();
            let timed = async {
                if queued == 0 || wake_at <= now {
                    // Empty, or work blocked by capacity: wait for a release
                    // or stop. A timer here would be a poll loop.
                    pending::<()>().await;
                } else {
                    let delay_ms = wake_at.saturating_sub(now).saturating_mul(1_000) as u64;
                    tokio::time::sleep(Duration::from_millis(delay_ms)).await;
                }
            };
            tokio::select! {
                biased;
                _ = self.stopping.cancelled() => break,
                _ = &mut notified => {}
                _ = timed => {}
            }
        }
    }

    /// Claim and spawn as many jobs as capacity allows. Runs until there is no
    /// eligible work or no free slot, so one wake drains a burst.
    async fn dispatch_available(&self) {
        let Ok(wa) = self.wa() else {
            return;
        };
        let mut parked_wake: Option<i64> = None;
        loop {
            if self.stopping.is_cancelled() {
                break;
            }
            if self.running_count() >= self.config.max_concurrent {
                break;
            }
            let now = Self::now();
            let counts = self.running_by_kind();
            // Phase 1: decide eligibility per kind. Only polite kinds consult
            // the gate, and only against their next claimable row — so the
            // check never scans the table and never holds a worker slot.
            let mut eligible: Vec<&'static str> = Vec::new();
            let mut deferred: Vec<(&'static str, QueuePolicy)> = Vec::new();
            for executor in self.registry.iter() {
                let Some(policy) = executor.queue_policy() else {
                    continue;
                };
                let kind = executor.kind();
                if counts.get(kind).copied().unwrap_or(0) >= policy.concurrency {
                    continue;
                }
                if policy.politeness {
                    let candidate = match job::next_candidate(&self.pool, &[kind], now).await {
                        Ok(candidate) => candidate,
                        Err(error) => {
                            tracing::warn!(error = %error, kind, "queue: politeness probe failed");
                            None
                        }
                    };
                    let Some(row) = candidate else {
                        continue;
                    };
                    if self.gate_defers(&row) {
                        deferred.push((kind, policy));
                        continue;
                    }
                }
                eligible.push(kind);
            }

            // Phase 2: reconcile the parked map (grace expiry can release a
            // deferred kind even while the gate still reports "defer").
            let mut newly_parked: Vec<&'static str> = Vec::new();
            let mut unparked: Vec<String> = Vec::new();
            let mut recheck = 0_u64;
            {
                let mut parked_kinds = self
                    .parked
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                for (kind, policy) in deferred {
                    let grace = Duration::from_secs(policy.politeness_grace_seconds);
                    let started = match parked_kinds.get(kind) {
                        Some(started) => *started,
                        None => {
                            let started = Instant::now();
                            parked_kinds.insert(kind.to_owned(), started);
                            newly_parked.push(kind);
                            started
                        }
                    };
                    let grace_expired = !grace.is_zero() && started.elapsed() >= grace;
                    if grace_expired {
                        parked_kinds.remove(kind);
                        unparked.push(kind.to_owned());
                        eligible.push(kind);
                    } else {
                        let interval = policy.politeness_recheck_seconds();
                        recheck = if recheck == 0 {
                            interval
                        } else {
                            recheck.min(interval)
                        };
                    }
                }
                for kind in &eligible {
                    if parked_kinds.remove(*kind).is_some() {
                        unparked.push((*kind).to_owned());
                    }
                }
            }

            for kind in newly_parked {
                if let Ok(ids) = job::queued_ids_for_kind(&self.pool, kind, 100).await {
                    // One read for the whole kind, then one guarded write per
                    // row. The publish happens after the write and outside the
                    // parked lock.
                    let rows = job::find_by_ids(&self.pool, &ids).await.unwrap_or_default();
                    for mut row in rows {
                        if job::set_waiting_reason(
                            wa,
                            &row.id,
                            Some(WaitingReason::PlaybackActive),
                            now,
                        )
                        .await
                        .unwrap_or(false)
                        {
                            row.waiting_reason = Some(WaitingReason::PlaybackActive);
                            self.emit_job_updated(notify::from_row(&row)).await;
                        }
                    }
                }
            }
            for kind in unparked {
                let parked_rows = match job::queued_ids_for_kind(&self.pool, &kind, 100).await {
                    Ok(ids) => job::find_by_ids(&self.pool, &ids).await.unwrap_or_default(),
                    Err(_) => Vec::new(),
                };
                let _ = job::clear_waiting_reason(wa, &kind, now).await;
                for mut row in parked_rows {
                    if row.waiting_reason.take().is_some() {
                        self.emit_job_updated(notify::from_row(&row)).await;
                    }
                }
            }
            if recheck > 0 {
                parked_wake = Some(now + recheck as i64);
            }
            if eligible.is_empty() {
                break;
            }

            let claimed = match job::claim_next(&self.pool, wa, &eligible, now).await {
                Ok(Some(job)) => job,
                Ok(None) => break,
                Err(error) => {
                    tracing::warn!(error = %error, "queue: claim failed");
                    // Nobody will notify for a transient DB failure; retry soon.
                    self.signal.set(self.signal.queued(), Some(now + 5));
                    break;
                }
            };

            let Some(executor) = self.registry.get(&claimed.kind) else {
                let finished = job::finish(
                    wa,
                    &claimed.id,
                    JobStatus::Failed,
                    Some("no executor registered for kind"),
                    now,
                )
                .await
                .unwrap_or(false);
                if finished {
                    let mut event = notify::from_row(&claimed);
                    event.status = JobStatus::Failed;
                    self.emit_job_updated(event).await;
                }
                continue;
            };

            let cancel = CancelToken::new();
            // Register the token BEFORE the state change is observable, so a
            // cancel that lands after this point always finds it.
            self.running
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .insert(
                    claimed.id.clone(),
                    RunningEntry {
                        kind: executor.kind(),
                        cancel: cancel.clone(),
                    },
                );
            // Claimed row is already `running`; publish before spawning so the
            // "started" hint cannot be overtaken by the job's own progress.
            self.emit_job_updated(notify::from_row(&claimed)).await;
            let this = self.clone();
            tokio::spawn(async move {
                this.run_job(claimed, executor, cancel).await;
            });
        }
        self.refresh_signal().await;
        if let Some(wake) = parked_wake {
            // Parking is a timed wake; capacity-blocked work waits on notify.
            self.signal.set(self.signal.queued(), Some(wake));
        }
    }

    /// Execute one claimed job and record exactly one verdict.
    async fn run_job(
        &self,
        row: JobRow,
        executor: Arc<dyn super::super::JobExecutor>,
        cancel: CancelToken,
    ) {
        let policy = executor.queue_policy().unwrap_or_default();
        let started_at = Self::now();
        let config = match serde_json::from_str::<serde_json::Value>(&row.config) {
            Ok(value) if value.is_object() => value,
            _ => {
                let Some(wa) = self.write_actor.as_ref() else {
                    self.finish_local(&row.id);
                    return;
                };
                let now = Self::now();
                let error = "invalid job payload";
                let finished = job::finish(wa, &row.id, JobStatus::Failed, Some(error), now)
                    .await
                    .unwrap_or(false);
                if finished {
                    let mut event = notify::from_row(&row);
                    event.status = JobStatus::Failed;
                    self.emit_job_updated(event).await;
                }
                self.record_run(&row, "failed", Some(error), None).await;
                self.finish_local(&row.id);
                self.refresh_signal().await;
                return;
            }
        };
        let ctx = JobContext {
            origin: JobOrigin::Queued(row.id.clone()),
            subject: row.subject.clone(),
            config,
            now: started_at,
            progress: ProgressReporter::new(
                row.id.clone(),
                Arc::new(QueueProgressSink::new(self.clone(), &row)),
            ),
            cancel: cancel.clone(),
        };

        let run = AssertUnwindSafe(executor.run(ctx)).catch_unwind();
        let timed_run = async {
            match policy.timeout_seconds {
                Some(seconds) => {
                    match tokio::time::timeout(Duration::from_secs(seconds), run).await {
                        Ok(result) => result,
                        Err(_) => Ok(Err(JobError::new(format!("timed out after {seconds}s")))),
                    }
                }
                None => run.await,
            }
        };

        tokio::pin!(timed_run);
        let verdict = tokio::select! {
            biased;
            _ = cancel.cancelled() => {
                // Give the handler a bounded chance to observe the token and
                // stop its child cleanly (the media layer reaps inside the
                // stop policy). The verdict is still Cancelled; only the
                // cleanup quality changes.
                let _ = tokio::time::timeout(CANCEL_UNWIND_GRACE, &mut timed_run).await;
                Verdict::Cancelled
            }
            result = &mut timed_run => Verdict::from_run(result),
        };

        let wa = match self.wa() {
            Ok(wa) => wa,
            Err(error) => {
                tracing::error!(job_id = %row.id, error = %error, "queue: no write actor");
                self.finish_local(&row.id);
                return;
            }
        };
        let finished_at = Self::now();
        let mut summary = None;

        if cancel.is_cancelled() {
            if self.shutting_down.load(Ordering::SeqCst) {
                // A deploy is not a failure: put the work back, bounded by the
                // interruption budget, undoing this claim's attempt.
                let requeued = row.interruptions < row.max_interruptions
                    && job::requeue_after_interruption(
                        wa,
                        &row.id,
                        row.attempts.saturating_sub(1),
                        row.interruptions + 1,
                        finished_at,
                    )
                    .await
                    .unwrap_or(false);
                if requeued {
                    self.record_run(&row, "interrupted", Some("interrupted by shutdown"), None)
                        .await;
                    let mut event = notify::from_row(&row);
                    event.status = JobStatus::Queued;
                    event.attempts = row.attempts.saturating_sub(1);
                    event.interruptions = row.interruptions + 1;
                    self.emit_job_updated(event).await;
                } else {
                    let error = "interrupted by shutdown";
                    let finished = job::finish_interrupted(
                        wa,
                        &row.id,
                        JobStatus::Failed,
                        Some(error),
                        row.attempts.saturating_sub(1),
                        row.interruptions + 1,
                        finished_at,
                    )
                    .await
                    .unwrap_or(false);
                    if finished {
                        let mut event = notify::from_row(&row);
                        event.status = JobStatus::Failed;
                        event.attempts = row.attempts.saturating_sub(1);
                        event.interruptions = row.interruptions + 1;
                        self.emit_job_updated(event).await;
                    }
                    self.record_run(&row, "failed", Some(error), None).await;
                }
            } else {
                // History before the terminal status: a reader that observes
                // the job as cancelled must already see this attempt's row.
                self.record_run(&row, "cancelled", None, None).await;
                let finished = job::finish(wa, &row.id, JobStatus::Cancelled, None, finished_at)
                    .await
                    .unwrap_or(false);
                if finished {
                    let mut event = notify::from_row(&row);
                    event.status = JobStatus::Cancelled;
                    self.emit_job_updated(event).await;
                }
            }
            self.finish_local(&row.id);
            return;
        }

        // A cancel may have landed while the handler was finishing; the
        // persisted flag is authoritative over a late Success.
        let current = job::find_by_id(&self.pool, &row.id).await.ok().flatten();
        if current
            .as_ref()
            .is_some_and(|current| current.cancel_requested || current.status != JobStatus::Running)
        {
            self.record_run(&row, "cancelled", None, None).await;
            let finished = job::finish(wa, &row.id, JobStatus::Cancelled, None, finished_at)
                .await
                .unwrap_or(false);
            if finished {
                let mut event = notify::from_row(&row);
                event.status = JobStatus::Cancelled;
                self.emit_job_updated(event).await;
            }
            self.finish_local(&row.id);
            self.refresh_signal().await;
            return;
        }

        let (status, error) = match verdict {
            Verdict::Succeeded(outcome) => {
                summary = outcome.summary;
                (JobStatus::Succeeded, None)
            }
            Verdict::Failed(error) => (JobStatus::Failed, Some(error)),
            Verdict::Panicked(message) => {
                // Persist a stable class; the payload stays in the server log.
                tracing::warn!(job_id = %row.id, panic = %message, "queue: job panicked");
                (JobStatus::Failed, Some("job panicked".to_owned()))
            }
            Verdict::Cancelled => (JobStatus::Cancelled, None),
        };

        let run_status = match status {
            JobStatus::Succeeded => "succeeded",
            JobStatus::Failed => "failed",
            JobStatus::Cancelled => "cancelled",
            JobStatus::Queued | JobStatus::Running => "failed",
        };
        // Attempt history first. Both transitions below can make this job
        // claimable or final — a retry becomes visible to the dispatcher, and
        // a terminal status is what the UI polls for — so a reader must never
        // observe the new state without its run row.
        self.record_run(&row, run_status, error.as_deref(), summary.as_deref())
            .await;

        // Retry a retryable failure in place (backoff), otherwise record it.
        let retry = status == JobStatus::Failed && row.attempts < row.max_attempts;
        if retry {
            let available_at =
                finished_at + retry_backoff_seconds(self.config.retry_base_seconds, row.attempts);
            let requeued =
                job::requeue_for_retry(wa, &row.id, available_at, error.as_deref(), finished_at)
                    .await
                    .unwrap_or(false);
            if requeued {
                let mut event = notify::from_row(&row);
                event.status = JobStatus::Queued;
                event.waiting_reason = None;
                self.emit_job_updated(event).await;
            }
        } else {
            let finished = job::finish(wa, &row.id, status, error.as_deref(), finished_at)
                .await
                .unwrap_or(false);
            if finished {
                let mut event = notify::from_row(&row);
                event.status = status;
                self.emit_job_updated(event).await;
            } else {
                // The row moved under us (e.g. cancelled); the run is still
                // recorded for the attempt history.
                tracing::debug!(job_id = %row.id, "queue: verdict lost the guard");
            }
        }

        self.finish_local(&row.id);
        self.refresh_signal().await;
    }

    /// Release the in-memory slot and wake the dispatcher.
    fn finish_local(&self, id: &JobId) {
        self.running
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(id);
        // `notify_one` leaves a permit behind, so a release that lands while
        // the loop is inside `dispatch_available` is not lost; `notify_waiters`
        // stores nothing and would stall already-queued work.
        self.notify.notify_one();
    }

    pub(super) fn running_count(&self) -> usize {
        self.running
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .len()
    }

    fn running_by_kind(&self) -> HashMap<&'static str, usize> {
        let mut counts: HashMap<&'static str, usize> = HashMap::new();
        for entry in self
            .running
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .values()
        {
            *counts.entry(entry.kind).or_insert(0) += 1;
        }
        counts
    }

    /// Whether the gate defers `row`. No gate configured = never defer.
    fn gate_defers(&self, row: &JobRow) -> bool {
        self.politeness
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_ref()
            .is_some_and(|gate| gate(row))
    }

    pub(super) async fn refresh_signal(&self) {
        if let Ok(stats) = job::queued_stats(&self.pool).await {
            self.signal
                .set(stats.queued.max(0) as u64, stats.min_available_at);
        }
    }

    async fn record_run(
        &self,
        row: &JobRow,
        status: &str,
        error: Option<&str>,
        summary: Option<&str>,
    ) {
        let Ok(wa) = self.wa() else {
            return;
        };
        let now = Self::now();
        // The claim's attempt number, not a fresh `COUNT(*)`: reading the
        // count here races with the previous attempt's insert when a retry
        // starts within the same second, and produced duplicate attempt rows.
        let attempt = row.attempts.max(1);
        if let Err(error) = job::insert_run(
            wa,
            &NewJobRun {
                id: crate::JobRunId::new(),
                job_id: row.id.clone(),
                attempt,
                started_at: row.started_at.unwrap_or(now),
                finished_at: Some(now),
                status: status.to_owned(),
                error: error.map(str::to_owned),
                summary: summary.map(str::to_owned),
            },
        )
        .await
        {
            tracing::warn!(job_id = %row.id, error = %error, "queue: run history write failed");
        }
        // Keep the per-job history bounded.
        let _ = job::prune_runs(wa, &row.id, 50).await;
    }
}

#[cfg(test)]
mod policy_checks {
    use super::*;
    use crate::services::ops::jobs::QueuePolicy;

    #[test]
    fn retry_backoff_grows_and_caps() {
        assert_eq!(retry_backoff_seconds(30, 1), 30);
        assert_eq!(retry_backoff_seconds(30, 2), 60);
        assert_eq!(retry_backoff_seconds(30, 3), 120);
        assert_eq!(retry_backoff_seconds(30, 20), 3_600);
        assert_eq!(retry_backoff_seconds(0, 1), 0);
    }

    #[test]
    fn default_policy_does_not_park() {
        assert!(!QueuePolicy::default().politeness);
    }
}
