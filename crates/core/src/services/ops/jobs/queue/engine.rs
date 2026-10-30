//! The queue engine: enqueue, claim, dispatch, progress, cancellation and
//! boot recovery.
//!
//! The queue is **event-driven**: the dispatcher sleeps on a notification plus
//! a computed next-availability instant, so an idle server performs no queue
//! database work at all. The `jobs` table is the source of truth; the in-memory
//! signal and per-kind counters are caches rebuilt from it at boot.

use super::super::{
    CancelToken, ExecutorRegistry, JobContext, JobError, JobKindInfo, JobOrigin, JobOutcome,
    JobProgressUpdate, ProgressReporter, ProgressSink, RecoverPolicy,
};
use crate::events::{EventBus, JobProgressChanged, JobStateChanged};
use crate::{JobId, JobStatus, UserId, WaitingReason};
use mariner_db::models::error::ModelError;
use mariner_db::models::job::{
    self, Job as JobRow, JobFilter, JobProgress, JobRun, NewJob, NewJobRun,
};
use mariner_db::write_actor::WriteActorHandle;
use sqlx::SqlitePool;
use std::collections::HashMap;
use std::future::pending;
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use thiserror::Error;
use tokio::sync::Notify;

use futures_util::FutureExt;

/// Hard ceiling on queued+running jobs, so a runaway caller cannot grow the
/// table without bound. Per-owner quotas are the calling feature's business.
const MAX_QUEUED_JOBS: i64 = 1_000;

/// Bounded wait for running handlers to unwind during shutdown.
const SHUTDOWN_GRACE: Duration = Duration::from_secs(10);

/// Retry backoff: `base`, 2×, 4× … capped at one hour.
fn retry_backoff_seconds(base: i64, attempts: i64) -> i64 {
    let exponent = attempts.saturating_sub(1).clamp(0, 7) as u32;
    base.max(0).saturating_mul(1_i64 << exponent).min(3_600)
}

/// Errors from the queue. Mapped to HTTP statuses by the API layer.
#[derive(Debug, Error)]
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

/// Bumped by the dispatcher to decide when to wake.
#[derive(Debug, Default)]
struct QueueSignal {
    queued: AtomicU64,
    next_available_at: AtomicI64,
}

impl QueueSignal {
    fn set(&self, queued: u64, next_available_at: Option<i64>) {
        self.queued.store(queued, Ordering::Relaxed);
        self.next_available_at
            .store(next_available_at.unwrap_or(i64::MAX), Ordering::Relaxed);
    }

    fn queued(&self) -> u64 {
        self.queued.load(Ordering::Relaxed)
    }

    fn next_available_at(&self) -> i64 {
        self.next_available_at.load(Ordering::Relaxed)
    }
}

struct RunningEntry {
    kind: &'static str,
    cancel: CancelToken,
}

/// The politeness predicate: `true` means "defer queue work right now".
type PolitenessGate = Arc<dyn Fn() -> bool + Send + Sync>;

/// On-demand job engine. Cheap to clone (all state is shared).
#[derive(Clone)]
pub struct QueueService {
    pool: SqlitePool,
    write_actor: Option<WriteActorHandle>,
    registry: ExecutorRegistry,
    config: QueueConfig,
    events: Option<EventBus>,
    signal: Arc<QueueSignal>,
    notify: Arc<Notify>,
    stopping: CancelToken,
    shutting_down: Arc<AtomicBool>,
    started: Arc<AtomicBool>,
    running: Arc<Mutex<HashMap<JobId, RunningEntry>>>,
    /// kind → instant it started parking.
    parked: Arc<Mutex<HashMap<String, Instant>>>,
    politeness: Arc<Mutex<Option<PolitenessGate>>>,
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
        }
    }

    pub fn with_write_actor(mut self, handle: WriteActorHandle) -> Self {
        self.write_actor = Some(handle);
        self
    }

    pub fn with_events(mut self, events: EventBus) -> Self {
        self.events = Some(events);
        self
    }

    pub fn with_config(mut self, config: QueueConfig) -> Self {
        self.config = config;
        self
    }

    /// Attach the "defer while playback is live" predicate. Only consulted by
    /// kinds whose policy opts into politeness.
    pub fn set_politeness(&self, gate: PolitenessGate) {
        *self
            .politeness
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(gate);
    }

    fn wa(&self) -> Result<&WriteActorHandle, QueueError> {
        self.write_actor
            .as_ref()
            .ok_or(QueueError::WriteActorNotConfigured)
    }

    fn now() -> i64 {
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
    // Producer surface
    // ------------------------------------------------------------------

    /// Enqueue one-off work. Coalesces on `dedupe_key` while a job is active.
    pub async fn enqueue(&self, request: EnqueueRequest) -> Result<EnqueueOutcome, QueueError> {
        let executor = self
            .registry
            .get(&request.kind)
            .ok_or_else(|| QueueError::UnknownKind(request.kind.clone()))?;
        let policy = executor
            .queue_policy()
            .ok_or_else(|| QueueError::NotQueueable(request.kind.clone()))?;
        if !request.config.is_object() {
            return Err(QueueError::InvalidPayload);
        }
        if executor.requires_subject() && request.subject.is_none() {
            return Err(QueueError::InvalidPayload);
        }
        let wa = self.wa()?;

        if let Some(key) = request.dedupe_key.as_deref() {
            if let Some(existing) = job::find_active_by_dedupe_key(&self.pool, key).await? {
                // Coalescing is owner-scoped: never hand one account another
                // account's job row.
                if existing.owner_user_id != request.owner_user_id {
                    return Err(QueueError::InvalidPayload);
                }
                return Ok(EnqueueOutcome::Existing(existing));
            }
        }

        let queued = job::queued_stats(&self.pool).await?.queued;
        if queued + self.running_count() as i64 >= MAX_QUEUED_JOBS {
            return Err(QueueError::Full);
        }

        let now = Self::now();
        let new = NewJob {
            id: JobId::new(),
            kind: request.kind.clone(),
            subject: request.subject,
            config: request.config.to_string(),
            priority: request.priority_override.unwrap_or(policy.priority),
            available_at: now,
            max_attempts: policy.max_attempts,
            max_interruptions: policy.max_interruptions,
            dedupe_key: request.dedupe_key,
            owner_user_id: request.owner_user_id,
            created_at: now,
        };
        let job = match job::insert(wa, &new).await {
            Ok(job) => job,
            // A racing enqueue won the dedupe key — return its job.
            Err(error) => {
                if let Some(key) = new.dedupe_key.as_deref() {
                    if let Some(existing) = job::find_active_by_dedupe_key(&self.pool, key).await? {
                        if existing.owner_user_id == new.owner_user_id {
                            return Ok(EnqueueOutcome::Existing(existing));
                        }
                        return Err(QueueError::InvalidPayload);
                    }
                }
                return Err(error.into());
            }
        };

        let is_parked = self
            .parked
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .contains_key(job.kind.as_str());
        if is_parked {
            let _ = job::set_waiting_reason(wa, &job.id, Some(WaitingReason::PlaybackActive), now)
                .await;
        }
        self.publish_state(&job.id, JobStatus::Queued).await;
        self.refresh_signal().await;
        self.notify.notify_one();
        Ok(EnqueueOutcome::Created(job))
    }

    // ------------------------------------------------------------------
    // Admin/read surface
    // ------------------------------------------------------------------

    pub async fn list(
        &self,
        filter: JobFilter,
    ) -> Result<(Vec<mariner_db::models::JobListRow>, i64), QueueError> {
        let rows = job::list(&self.pool, &filter).await?;
        let total = job::count(&self.pool, &filter).await?;
        Ok((rows, total))
    }

    pub async fn get(&self, id: &JobId) -> Result<JobRow, QueueError> {
        job::find_by_id(&self.pool, id)
            .await?
            .ok_or_else(|| QueueError::NotFound(id.to_string()))
    }

    /// Detail with the owner's name (admin detail/cancel/retry responses).
    pub async fn get_with_owner(
        &self,
        id: &JobId,
    ) -> Result<mariner_db::models::JobListRow, QueueError> {
        job::find_by_id_with_owner(&self.pool, id)
            .await?
            .ok_or_else(|| QueueError::NotFound(id.to_string()))
    }

    pub async fn runs(&self, id: &JobId, limit: i64) -> Result<Vec<JobRun>, QueueError> {
        Ok(job::recent_runs(&self.pool, id, limit).await?)
    }

    /// Cancel a job: queued jobs transition immediately; running jobs are asked
    /// to stop and the handler records the verdict. Terminal jobs are returned
    /// unchanged (idempotent).
    pub async fn cancel(
        &self,
        id: &JobId,
        viewer: Option<&UserId>,
        is_admin: bool,
    ) -> Result<JobRow, QueueError> {
        // Read first: a missing job is a 404 even on a misconfigured writer.
        let current = self.get(id).await?;
        if let Some(viewer) = viewer {
            if !is_admin && current.owner_user_id.as_ref() != Some(viewer) {
                return Err(QueueError::NotFound(id.to_string()));
            }
        }
        let wa = self.wa()?;
        let now = Self::now();
        match current.status {
            JobStatus::Queued => {
                if !job::cancel_queued(wa, id, now).await? {
                    // It was claimed between our read and the guarded write.
                    job::request_cancel(wa, id, now).await?;
                    self.cancel_running_token(id);
                }
            }
            JobStatus::Running => {
                job::request_cancel(wa, id, now).await?;
                self.cancel_running_token(id);
            }
            JobStatus::Succeeded | JobStatus::Failed | JobStatus::Cancelled => {}
        }
        let updated = self.get(id).await?;
        self.publish_state(&updated.id, updated.status).await;
        self.refresh_signal().await;
        Ok(updated)
    }

    /// Retry a failed/cancelled job in place: same row, fresh budgets, history
    /// preserved in `job_runs`.
    pub async fn retry(
        &self,
        id: &JobId,
        viewer: Option<&UserId>,
        is_admin: bool,
    ) -> Result<JobRow, QueueError> {
        let current = self.get(id).await?;
        if let Some(viewer) = viewer {
            if !is_admin && current.owner_user_id.as_ref() != Some(viewer) {
                return Err(QueueError::NotFound(id.to_string()));
            }
        }
        let queueable = self
            .registry
            .get(&current.kind)
            .is_some_and(|executor| executor.queue_policy().is_some());
        if !queueable {
            return Err(QueueError::NotQueueable(current.kind.clone()));
        }
        let wa = self.wa()?;
        if !matches!(current.status, JobStatus::Failed | JobStatus::Cancelled) {
            return Err(QueueError::NotRetryable(current.status));
        }
        if !job::reset_for_retry(&self.pool, wa, id, Self::now()).await? {
            // Lost a race with another transition — report the current state.
            return Err(QueueError::NotRetryable(self.get(id).await?.status));
        }
        let updated = self.get(id).await?;
        self.publish_state(&updated.id, updated.status).await;
        self.refresh_signal().await;
        self.notify.notify_one();
        Ok(updated)
    }

    /// Cancel the in-memory token for a running job, when this process owns it.
    fn cancel_running_token(&self, id: &JobId) {
        let token = self
            .running
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(id)
            .map(|entry| entry.cancel.clone());
        if let Some(token) = token {
            token.cancel();
        }
    }

    // ------------------------------------------------------------------
    // Engine lifecycle
    // ------------------------------------------------------------------

    /// Recover interrupted work, then start dispatching. Idempotent.
    pub async fn start(&self) -> Result<(), QueueError> {
        if self.started.load(Ordering::SeqCst) {
            return Ok(());
        }
        // Recover before publishing "started": a failed recovery must leave the
        // queue retryable, not silently dead.
        self.recover().await?;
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
        Ok(())
    }

    /// Retention: terminal jobs older than a week (runs cascade with the job).
    pub async fn prune_history(&self) -> Result<usize, QueueError> {
        let wa = self.wa()?;
        let before = Self::now() - 7 * 86_400;
        Ok(job::prune_terminal(&self.pool, wa, before, 500).await?)
    }

    /// Stop claiming, ask running handlers to stop, and give them a bounded
    /// window to unwind. Running jobs are requeued as interruptions (bounded by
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
        self.started.store(false, Ordering::SeqCst);
    }

    /// Boot reconciliation: a `running` row with no live handler was interrupted
    /// by process death. Cancelled rows stay cancelled; the rest requeue or fail
    /// per policy — `attempts` is undone because no verdict was produced.
    async fn recover(&self) -> Result<(), QueueError> {
        let wa = self.wa()?;
        let now = Self::now();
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
                self.record_run(&row, "cancelled", Some("cancelled before restart"), None)
                    .await;
                self.publish_state(&row.id, JobStatus::Cancelled).await;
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
                self.record_run(&row, "interrupted", Some("interrupted by restart"), None)
                    .await;
                self.publish_state(&row.id, JobStatus::Queued).await;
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
                self.record_run(&row, "interrupted", Some(error), None)
                    .await;
                self.publish_state(&row.id, JobStatus::Failed).await;
            }
        }
        self.refresh_signal().await;
        Ok(())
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
            // Probe the gate lazily: most kinds never opt into politeness.
            let mut gate_blocks: Option<bool> = None;
            let mut eligible: Vec<&'static str> = Vec::new();
            let mut newly_parked: Vec<&'static str> = Vec::new();
            let mut unparked: Vec<String> = Vec::new();
            let mut recheck = 0_u64;
            {
                let mut parked_kinds = self
                    .parked
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                for executor in self.registry.iter() {
                    let Some(policy) = executor.queue_policy() else {
                        continue;
                    };
                    let kind = executor.kind();
                    if counts.get(kind).copied().unwrap_or(0) >= policy.concurrency {
                        continue;
                    }
                    if policy.politeness {
                        let blocks = *gate_blocks.get_or_insert_with(|| self.gate_blocks());
                        if blocks {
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
                            if !grace_expired {
                                let interval = policy.politeness_recheck_seconds();
                                recheck = if recheck == 0 {
                                    interval
                                } else {
                                    recheck.min(interval)
                                };
                                continue;
                            }
                        }
                        if parked_kinds.remove(kind).is_some() {
                            unparked.push(kind.to_owned());
                        }
                    }
                    eligible.push(kind);
                }
            }

            for kind in newly_parked {
                if let Ok(ids) = job::queued_ids_for_kind(&self.pool, kind, 100).await {
                    for id in ids {
                        let _ = job::set_waiting_reason(
                            wa,
                            &id,
                            Some(WaitingReason::PlaybackActive),
                            now,
                        )
                        .await;
                    }
                }
            }
            for kind in unparked {
                let _ = job::clear_waiting_reason(&self.pool, wa, &kind, now).await;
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
                    break;
                }
            };

            let Some(executor) = self.registry.get(&claimed.kind) else {
                let _ = job::finish(
                    wa,
                    &claimed.id,
                    JobStatus::Failed,
                    Some("no executor registered for kind"),
                    now,
                )
                .await;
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
            self.publish_state(&claimed.id, JobStatus::Running).await;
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
                let _ = job::finish(wa, &row.id, JobStatus::Failed, Some(error), now).await;
                self.record_run(&row, "failed", Some(error), None).await;
                self.publish_state(&row.id, JobStatus::Failed).await;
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
                Arc::new(QueueProgressSink::new(self.clone())),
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

        let verdict = tokio::select! {
            biased;
            _ = cancel.cancelled() => Verdict::Cancelled,
            result = timed_run => Verdict::from_run(result),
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
                    self.publish_state(&row.id, JobStatus::Queued).await;
                } else {
                    let error = "interrupted by shutdown";
                    let _ = job::finish_interrupted(
                        wa,
                        &row.id,
                        JobStatus::Failed,
                        Some(error),
                        row.attempts.saturating_sub(1),
                        row.interruptions + 1,
                        finished_at,
                    )
                    .await;
                    self.record_run(&row, "failed", Some(error), None).await;
                    self.publish_state(&row.id, JobStatus::Failed).await;
                }
            } else {
                let _ = job::finish(wa, &row.id, JobStatus::Cancelled, None, finished_at).await;
                self.record_run(&row, "cancelled", None, None).await;
                self.publish_state(&row.id, JobStatus::Cancelled).await;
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
            let _ = job::finish(wa, &row.id, JobStatus::Cancelled, None, finished_at).await;
            self.record_run(&row, "cancelled", None, None).await;
            self.publish_state(&row.id, JobStatus::Cancelled).await;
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

        // Retry a retryable failure in place (backoff), otherwise record it.
        let retry = status == JobStatus::Failed && row.attempts < row.max_attempts;
        if retry {
            let available_at =
                finished_at + retry_backoff_seconds(self.config.retry_base_seconds, row.attempts);
            let _ =
                job::requeue_for_retry(wa, &row.id, available_at, error.as_deref(), finished_at)
                    .await;
        } else if !job::finish(wa, &row.id, status, error.as_deref(), finished_at)
            .await
            .unwrap_or(false)
        {
            // The row moved under us (e.g. cancelled); the run is still recorded
            // for the attempt history.
            tracing::debug!(job_id = %row.id, "queue: verdict lost the guard");
        }

        let run_status = match status {
            JobStatus::Succeeded => "succeeded",
            JobStatus::Failed => "failed",
            JobStatus::Cancelled => "cancelled",
            JobStatus::Queued | JobStatus::Running => "failed",
        };
        self.record_run(&row, run_status, error.as_deref(), summary.as_deref())
            .await;
        let published = self
            .get(&row.id)
            .await
            .map(|current| current.status)
            .unwrap_or(status);
        self.publish_state(&row.id, published).await;
        self.finish_local(&row.id);
        self.refresh_signal().await;
    }

    /// Release the in-memory slot and wake the dispatcher.
    fn finish_local(&self, id: &JobId) {
        self.running
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(id);
        self.notify.notify_waiters();
    }

    fn running_count(&self) -> usize {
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

    fn gate_blocks(&self) -> bool {
        self.politeness
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_ref()
            .is_some_and(|gate| gate())
    }

    async fn refresh_signal(&self) {
        if let Ok(stats) = job::queued_stats(&self.pool).await {
            self.signal
                .set(stats.queued.max(0) as u64, stats.min_available_at);
        }
    }

    async fn publish_state(&self, id: &JobId, status: JobStatus) {
        if let Some(events) = &self.events {
            events
                .publish(&JobStateChanged {
                    job_id: id.to_string(),
                    status: status.as_str().to_owned(),
                })
                .await;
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
        let attempt = job::count_runs(&self.pool, &row.id)
            .await
            .unwrap_or(0)
            .saturating_add(1);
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
    }
}

/// Outcome of one run, after unwinding and timeout handling.
enum Verdict {
    Succeeded(JobOutcome),
    Failed(String),
    Cancelled,
    Panicked(String),
}

impl Verdict {
    fn from_run(
        result: Result<Result<JobOutcome, JobError>, Box<dyn std::any::Any + Send>>,
    ) -> Self {
        match result {
            Ok(Ok(outcome)) => Verdict::Succeeded(outcome),
            Ok(Err(error)) => Verdict::Failed(error.to_string()),
            Err(panic) => {
                let message = panic
                    .downcast_ref::<&str>()
                    .map(|value| (*value).to_owned())
                    .or_else(|| panic.downcast_ref::<String>().cloned())
                    .unwrap_or_else(|| "unknown panic".to_owned());
                Verdict::Panicked(message)
            }
        }
    }
}

/// Persists a handler's progress (throttled) and publishes the numeric event.
struct QueueProgressSink {
    service: QueueService,
    last_write: Mutex<Option<Instant>>,
    last_update: Mutex<Option<JobProgressUpdate>>,
}

impl QueueProgressSink {
    fn new(service: QueueService) -> Self {
        Self {
            service,
            last_write: Mutex::new(None),
            last_update: Mutex::new(None),
        }
    }
}

#[async_trait::async_trait]
impl ProgressSink for QueueProgressSink {
    async fn report(&self, job_id: JobId, update: JobProgressUpdate) {
        {
            let mut last = self
                .last_update
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if last.as_ref() == Some(&update) {
                return;
            }
            *last = Some(update);
        }
        {
            let mut last = self
                .last_write
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if last.is_some_and(|instant| instant.elapsed() < Duration::from_secs(1)) {
                return;
            }
            *last = Some(Instant::now());
        }
        let Ok(wa) = self.service.wa() else {
            return;
        };
        let now = QueueService::now();
        let stored = JobProgress {
            done: update.done,
            total: update.total,
            unit: update.unit,
            rate: update.rate,
        };
        let _ = job::set_progress(wa, &job_id, &stored, now).await;
        if let Some(events) = &self.service.events {
            events
                .publish(&JobProgressChanged {
                    job_id: job_id.to_string(),
                    done: update.done,
                    total: update.total,
                    unit: update.unit.as_str().to_owned(),
                })
                .await;
        }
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
