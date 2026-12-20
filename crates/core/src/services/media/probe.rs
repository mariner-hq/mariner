//! Technical probing: runs ffprobe per item in parallel and stores the results.
//!
//! Each item independently checks freshness (mtime ≤ stored `updated_at`) before
//! spawning ffprobe. A semaphore bounds concurrent spawns, and each probe has a
//! timeout so a hung NFS mount can't block the batch. Failures are counted but
//! never propagated — probing is best-effort derived data.

use crate::events::{EventBus, ProbeBatchProgress};
use crate::services::{EnqueueRequest, JobContext, JobError, JobOutcome, QueueError, QueueService};
use crate::{ItemId, LibraryId};
use mariner_db::models;
use mariner_db::write_actor::{SqlValue, TableName, WriteActorHandle, WriteCommand};
use mariner_media::probe::{FfprobeRunner, ProbeRunner};
use sqlx::SqlitePool;
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{OwnedSemaphorePermit, Semaphore, oneshot};

mod scan;

/// Queue kind for one item probe job (on-demand single-item requests).
pub const JOB_KIND: &str = "probe";

/// Queue kind for one scan's bulk probe run. One row per scan keeps a large
/// library from competing for the queue's 1,000-active-job ceiling, following
/// the `enrich` bulk-job precedent.
pub const SCAN_JOB_KIND: &str = "probe_scan";

struct ProbeCounters {
    total_processed: AtomicU64,
    enqueued_total: AtomicU64,
    probed: AtomicU64,
    already_fresh: AtomicU64,
    failed: AtomicU64,
    generation: AtomicU64,
    /// Accepted scan jobs not yet completed or cancelled.
    pending_jobs: AtomicU64,
    /// Set while a tracked run awaits its final status write.
    run_active: AtomicBool,
    /// Set by cancellation: queued scan jobs are cancelled and the run finalizes `cancelled`.
    cancel_requested: AtomicBool,
    /// True while the scan feeding path is still accepting work. Finalization is
    /// blocked until the orchestrator seals the run, so a fast job cannot close
    /// the run while its enqueue is still in flight.
    feeding: AtomicBool,
    /// Short-lived guard for run lifecycle transitions (start, seal, cancel,
    /// recovered adoption) so they cannot interleave field updates.
    lifecycle: Mutex<()>,
}

impl Default for ProbeCounters {
    fn default() -> Self {
        Self {
            total_processed: AtomicU64::new(0),
            enqueued_total: AtomicU64::new(0),
            probed: AtomicU64::new(0),
            already_fresh: AtomicU64::new(0),
            failed: AtomicU64::new(0),
            generation: AtomicU64::new(0),
            pending_jobs: AtomicU64::new(0),
            run_active: AtomicBool::new(false),
            cancel_requested: AtomicBool::new(false),
            feeding: AtomicBool::new(false),
            lifecycle: Mutex::new(()),
        }
    }
}

impl ProbeCounters {
    fn reset(&self) {
        self.total_processed.store(0, Ordering::Relaxed);
        self.enqueued_total.store(0, Ordering::Relaxed);
        self.probed.store(0, Ordering::Relaxed);
        self.already_fresh.store(0, Ordering::Relaxed);
        self.failed.store(0, Ordering::Relaxed);
        self.pending_jobs.store(0, Ordering::SeqCst);
        self.run_active.store(false, Ordering::SeqCst);
        self.cancel_requested.store(false, Ordering::SeqCst);
        self.feeding.store(false, Ordering::SeqCst);
        self.generation.fetch_add(1, Ordering::Relaxed);
    }
}

fn probe_counters_for(
    map: &Mutex<HashMap<LibraryId, Arc<ProbeCounters>>>,
    id: &LibraryId,
) -> Arc<ProbeCounters> {
    let mut m = map.lock().unwrap_or_else(|e| e.into_inner());
    m.entry(id.clone())
        .or_insert_with(|| Arc::new(ProbeCounters::default()))
        .clone()
}

/// Origin tag recorded on scan-fed probe jobs so cancellation can target only
/// work created by the current scan run.
pub(crate) const SCAN_ORIGIN: &str = "scan";

#[derive(Debug, Clone)]
pub struct ProbeInput {
    pub library_id: LibraryId,
    pub item_id: ItemId,
    pub path: String,
    pub mtime: i64,
    /// File size at request time — the source-version evidence.
    pub size: i64,
}

#[derive(serde::Serialize)]
struct ProbeJobConfig<'a> {
    library_id: String,
    generation: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    origin: Option<&'a str>,
}

#[derive(Debug, Clone, Default)]
pub struct ProbeBatchReport {
    pub probed: usize,
    pub already_fresh: usize,
    pub failed: usize,
    /// Which files failed and why, so operators can find corrupt files.
    pub failures: Vec<ProbeFailure>,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct ProbeFailure {
    pub item_id: ItemId,
    pub path: String,
    pub reason: String,
}

/// Account for one finished or cancelled job and finalize once none remain.
async fn finish_probe_job(
    counters: &Arc<Mutex<HashMap<LibraryId, Arc<ProbeCounters>>>>,
    lid: &LibraryId,
    write_actor: &WriteActorHandle,
) {
    let c = probe_counters_for(counters, lid);
    let _ = c
        .pending_jobs
        .try_update(Ordering::SeqCst, Ordering::SeqCst, |v| {
            Some(v.saturating_sub(1))
        });
    probe_maybe_finalize(counters, lid, write_actor).await;
}

/// Completion write for a probe run — the probe analog of enrichment's
/// `maybe_finalize`. Called after every task, after the feeding path seals the
/// run, and from cancellation so a run never sticks at 'running'. Single-winner
/// via `compare_exchange` on `run_active`; `pending_jobs == 0` and a closed feed
/// are the gate.
async fn probe_maybe_finalize(
    counters: &Arc<Mutex<HashMap<LibraryId, Arc<ProbeCounters>>>>,
    lid: &LibraryId,
    write_actor: &WriteActorHandle,
) {
    let c = probe_counters_for(counters, lid);
    if !c.run_active.load(Ordering::SeqCst) {
        return;
    }
    if c.feeding.load(Ordering::SeqCst) {
        return;
    }
    if c.pending_jobs.load(Ordering::SeqCst) != 0 {
        return;
    }
    if c.run_active
        .compare_exchange(true, false, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return;
    }
    let accepted = c.enqueued_total.load(Ordering::Relaxed);
    let (tx, rx) = oneshot::channel();
    if accepted == 0 {
        // Nothing was accepted (cancel before enqueue, or the queue was full):
        // preserve the DB-stamped total and mark the run terminal instead of
        // leaving it 'running'.
        let _ = write_actor
            .send_low(WriteCommand::GenericUpdate {
                table: TableName::Libraries,
                set_columns: vec!["probe_status"],
                set_values: vec![SqlValue::text("cancelled")],
                filter_columns: vec!["id", "probe_status"],
                filter_values: vec![SqlValue::text(lid.as_str()), SqlValue::text("running")],
                reply: tx,
            })
            .await;
        if let Ok(Err(e)) = rx.await {
            tracing::error!(library_id = %lid, error = %e, "empty probe cancelled status write failed");
        }
        return;
    }
    let status = if c.cancel_requested.load(Ordering::SeqCst) {
        "cancelled"
    } else {
        "done"
    };
    let _ = write_actor
        .send_low(WriteCommand::GenericUpdate {
            table: TableName::Libraries,
            set_columns: vec!["probe_status", "probe_done", "probe_total", "probe_failed"],
            set_values: vec![
                SqlValue::text(status),
                SqlValue::integer(c.total_processed.load(Ordering::Relaxed) as i64),
                SqlValue::integer(accepted as i64),
                SqlValue::integer(c.failed.load(Ordering::Relaxed) as i64),
            ],
            filter_columns: vec!["id", "probe_status", "probe_total"],
            filter_values: vec![
                SqlValue::text(lid.as_str()),
                SqlValue::text("running"),
                SqlValue::integer(accepted as i64),
            ],
            reply: tx,
        })
        .await;
    if let Ok(Err(e)) = rx.await {
        tracing::error!(library_id = %lid, error = %e, "probe completion status write failed");
    }
}

/// Runs technical probes for media items in parallel.
#[derive(Clone)]
pub struct ProbeService {
    pool: SqlitePool,
    runner: Arc<dyn ProbeRunner>,
    max_concurrent: usize,
    per_probe_timeout: Duration,
    events: Option<EventBus>,
    write_actor: WriteActorHandle,
    /// Shared so the executor captured by the job registry becomes queue-aware
    /// once boot attaches the queue (the queue needs the registry first).
    queue: Arc<std::sync::OnceLock<QueueService>>,
    /// Bounds live ffprobe processes across item jobs and bulk scan jobs alike.
    probe_permits: Arc<Semaphore>,
    counters: Arc<Mutex<HashMap<LibraryId, Arc<ProbeCounters>>>>,
    /// Cancels probes outside the job queue (scan batches, on-demand singles);
    /// queued jobs carry their own token.
    shutdown: Option<crate::shutdown::ShutdownCoordinator>,
}

impl ProbeService {
    pub fn new(pool: SqlitePool, max_concurrent: usize, write_actor: WriteActorHandle) -> Self {
        assert!(max_concurrent > 0, "max_concurrent must be at least 1");
        Self {
            pool,
            runner: Arc::new(FfprobeRunner),
            max_concurrent,
            per_probe_timeout: Duration::from_secs(30),
            events: None,
            write_actor,
            queue: Arc::new(std::sync::OnceLock::new()),
            probe_permits: Arc::new(Semaphore::new(max_concurrent)),
            counters: Arc::new(Mutex::new(HashMap::new())),
            shutdown: None,
        }
    }

    /// In-flight probes stop their ffprobe child with a bounded `SIGTERM`→`SIGKILL`.
    pub fn with_shutdown(mut self, coordinator: crate::shutdown::ShutdownCoordinator) -> Self {
        self.shutdown = Some(coordinator);
        self
    }

    fn shutdown_token(&self) -> tokio_util::sync::CancellationToken {
        self.shutdown
            .as_ref()
            .map(|coordinator| coordinator.token())
            .unwrap_or_default()
    }

    #[cfg(any(test, feature = "test-utils"))]
    pub async fn new_for_test(
        pool: SqlitePool,
        max_concurrent: usize,
        write_actor: WriteActorHandle,
    ) -> Self {
        Self::new(pool, max_concurrent, write_actor)
    }

    /// Replace the runner, e.g. with a mock in tests.
    pub fn with_runner(mut self, runner: Arc<dyn ProbeRunner>) -> Self {
        self.runner = runner;
        self
    }

    pub fn with_events(mut self, events: EventBus) -> Self {
        self.events = Some(events);
        self
    }

    pub fn with_per_probe_timeout(mut self, dur: Duration) -> Self {
        self.per_probe_timeout = dur;
        self
    }

    /// Rebuilders pass this back so the timeout survives a new service.
    pub fn per_probe_timeout(&self) -> Duration {
        self.per_probe_timeout
    }

    /// Acquire one of the shared ffprobe permits, waking on cancellation while
    /// waiting so a saturated scan cannot delay a cancelled run.
    async fn acquire_probe_permit(
        &self,
        cancel: &tokio_util::sync::CancellationToken,
    ) -> Option<OwnedSemaphorePermit> {
        tokio::select! {
            biased;
            _ = cancel.cancelled() => None,
            permit = self.probe_permits.clone().acquire_owned() => permit.ok(),
        }
    }

    /// Run one probe under the shared concurrency limit.
    async fn probe_input(
        &self,
        input: ProbeInput,
        cancel: tokio_util::sync::CancellationToken,
    ) -> ProbeOutcome {
        let Some(_permit) = self.acquire_probe_permit(&cancel).await else {
            return ProbeOutcome::Cancelled;
        };
        if cancel.is_cancelled() {
            return ProbeOutcome::Cancelled;
        }
        probe_one(
            &self.pool,
            self.runner.as_ref(),
            &input,
            self.per_probe_timeout,
            &self.write_actor,
            &cancel,
        )
        .await
    }

    /// Probe one file, honouring the freshness guard. This is the per-item entry
    /// point for the enrichment worker pool; bulk callers use
    /// [`probe_batch`](Self::probe_batch) for parallel throughput.
    pub async fn probe_single(&self, input: &ProbeInput) -> ProbeOutcome {
        let cancel = self.shutdown_token();
        self.probe_input(input.clone(), cancel).await
    }

    /// Shared by every clone, so the registry's executor sees the queue once boot
    /// attaches it.
    pub fn with_queue(self, queue: QueueService) -> Self {
        let _ = self.queue.set(queue);
        self
    }

    /// Per-kind queue concurrency (`[enrichment] probe_max_concurrent`).
    pub fn max_concurrent(&self) -> usize {
        self.max_concurrent
    }

    pub fn has_workers(&self) -> bool {
        self.queue.get().is_some()
    }

    /// Begin a tracked scan-probe run: resets the counters and marks it active.
    /// **Owns the reset** — callers must not also call
    /// [`reset_counters`](Self::reset_counters).
    pub fn note_run_started(&self, library_id: &LibraryId) {
        let c = probe_counters_for(&self.counters, library_id);
        let _guard = c.lifecycle.lock().unwrap_or_else(|e| e.into_inner());
        c.reset();
        c.run_active.store(true, Ordering::SeqCst);
        c.feeding.store(true, Ordering::SeqCst);
    }

    /// True while a tracked run is active — the busy gate for re-scan rejection.
    pub fn active(&self, library_id: &LibraryId) -> bool {
        if !self.has_workers() {
            return false;
        }
        self.counters
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(library_id)
            .is_some_and(|c| c.run_active.load(Ordering::Relaxed))
    }

    pub fn reset_counters(&self, library_id: &LibraryId) {
        let c = probe_counters_for(&self.counters, library_id);
        let _guard = c.lifecycle.lock().unwrap_or_else(|e| e.into_inner());
        c.reset();
    }

    /// Enqueue one job per item, returning how many were created (an item already
    /// queued coalesces on its dedupe key). A full queue stops the batch; the
    /// remainder is covered by on-demand requests or a later scan. Used for
    /// on-demand single-item probes; scan-fed work goes through the bulk scan job.
    pub async fn enqueue_probes(&self, items: Vec<ProbeInput>) -> usize {
        self.enqueue_probes_inner(items, None).await
    }

    /// Enqueue scan-fed per-item probe jobs, tagged so cancelling the scan run can
    /// cancel only this scan's queued work. Retained for compatibility with queued
    /// jobs and tests; the orchestrator now feeds one bulk scan job per run.
    pub async fn enqueue_scan_probes(&self, items: Vec<ProbeInput>) -> usize {
        self.enqueue_probes_inner(items, Some(SCAN_ORIGIN)).await
    }

    async fn enqueue_probes_inner(&self, items: Vec<ProbeInput>, origin: Option<&str>) -> usize {
        let Some(queue) = self.queue.get() else {
            return 0;
        };
        let tracked = origin == Some(SCAN_ORIGIN);
        let mut accepted = 0usize;
        for input in items {
            let c = probe_counters_for(&self.counters, &input.library_id);
            if tracked && c.cancel_requested.load(Ordering::Relaxed) {
                break;
            }
            let generation = c.generation.load(Ordering::Relaxed);
            let config = serde_json::to_value(ProbeJobConfig {
                library_id: input.library_id.to_string(),
                generation,
                origin,
            })
            .unwrap_or(serde_json::Value::Null);
            let request = EnqueueRequest::new(JOB_KIND)
                .subject(Some(input.item_id.to_string()))
                .config(config)
                .dedupe_key(Some(format!("{JOB_KIND}:{}", input.item_id)));
            match queue.enqueue(request).await {
                Ok(outcome) => {
                    if outcome.is_created() {
                        if tracked {
                            c.enqueued_total.fetch_add(1, Ordering::Relaxed);
                            c.pending_jobs.fetch_add(1, Ordering::Relaxed);
                        }
                        accepted += 1;
                    }
                }
                Err(QueueError::Full) => break,
                Err(error) => {
                    tracing::warn!(item_id = %input.item_id, error = %error, "probe enqueue failed");
                }
            }
        }
        accepted
    }

    /// Cancel the active scan probe run: transition this scan's queued jobs to
    /// `cancelled`, signal a running bulk job to stop promptly, and finalize as
    /// `cancelled` once nothing remains pending. Remaining candidates stay pending.
    pub async fn cancel_run(&self, library_id: &LibraryId) {
        let c = probe_counters_for(&self.counters, library_id);
        let (active, generation) = {
            let _guard = c.lifecycle.lock().unwrap_or_else(|e| e.into_inner());
            c.cancel_requested.store(true, Ordering::SeqCst);
            c.feeding.store(false, Ordering::SeqCst);
            (
                c.run_active.load(Ordering::SeqCst),
                c.generation.load(Ordering::Relaxed),
            )
        };
        // While local counters are inactive, a recovered bulk job may already
        // be queued or running after a restart; cancel by library scope so it
        // cannot start probing after the operator asked to stop.
        let generation_filter = active.then_some(generation);
        let mut cancelled_any = false;
        if let Some(queue) = self.queue.get() {
            match models::job::find_active_scan_probe_jobs(
                &self.pool,
                SCAN_ORIGIN,
                library_id.as_str(),
                generation_filter,
            )
            .await
            {
                Ok(rows) => {
                    cancelled_any = !rows.is_empty();
                    for row in rows {
                        match queue.cancel(&row.id, None, true).await {
                            Ok(job) if job.status == crate::JobStatus::Cancelled => {
                                if row.status == crate::JobStatus::Queued {
                                    let _ = c.pending_jobs.try_update(
                                        Ordering::SeqCst,
                                        Ordering::SeqCst,
                                        |v| Some(v.saturating_sub(1)),
                                    );
                                }
                            }
                            Ok(_) => {}
                            Err(error) => {
                                tracing::warn!(
                                    %library_id,
                                    job_id = %row.id,
                                    error = %error,
                                    "failed to cancel scan probe job"
                                );
                            }
                        }
                    }
                }
                Err(error) => {
                    tracing::warn!(%library_id, error = %error, "failed to list scan probe jobs");
                }
            }
        }
        if active {
            probe_maybe_finalize(&self.counters, library_id, &self.write_actor).await;
        } else if cancelled_any {
            // A recovered job was cancelled before it adopted the process
            // counters; close the crash-leftover running status here.
            self.write_probe_status_if_running(library_id, "cancelled")
                .await;
        }
    }

    async fn write_probe_status_if_running(&self, library_id: &LibraryId, status: &str) {
        let (tx, rx) = oneshot::channel();
        let _ = self
            .write_actor
            .send_low(WriteCommand::GenericUpdate {
                table: TableName::Libraries,
                set_columns: vec!["probe_status"],
                set_values: vec![SqlValue::text(status)],
                filter_columns: vec!["id", "probe_status"],
                filter_values: vec![
                    SqlValue::text(library_id.as_str()),
                    SqlValue::text("running"),
                ],
                reply: tx,
            })
            .await;
        if let Ok(Err(error)) = rx.await {
            tracing::error!(%library_id, %error, %status, "probe status write failed");
        }
    }

    /// Filter scan candidates through the per-item retry budget, so a terminal
    /// failure is not re-spawned every scan.
    pub async fn retain_retryable(
        &self,
        items: Vec<models::media_item::MediaItem>,
    ) -> Vec<models::media_item::MediaItem> {
        if items.is_empty() {
            return items;
        }
        let ids: Vec<ItemId> = items.iter().map(|item| item.id.clone()).collect();
        let states = match models::probe_state::find_for_items_batch(&self.pool, &ids).await {
            Ok(states) => states,
            Err(error) => {
                tracing::warn!(
                    error = %error,
                    "probe verdict batch read failed; retrying every candidate"
                );
                Default::default()
            }
        };
        let now = crate::util::now_secs().unwrap_or(i64::MAX);
        items
            .into_iter()
            .filter(|item| {
                crate::services::background_retry_due(
                    states.get(&item.id),
                    item.mtime,
                    item.size,
                    now,
                )
            })
            .collect()
    }

    /// Execute one queued `probe` job for one item.
    pub async fn run_job(&self, ctx: JobContext) -> Result<JobOutcome, JobError> {
        let subject = ctx
            .subject
            .as_deref()
            .ok_or_else(|| JobError::new("probe job requires an item subject"))?;
        let item_id = ItemId::parse_str(subject).map_err(|e| JobError::new(e.to_string()))?;
        let tracked =
            ctx.config.get("origin").and_then(serde_json::Value::as_str) == Some(SCAN_ORIGIN);
        let generation = ctx
            .config
            .get("generation")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0);
        let item = models::media_item::find_by_id(&self.pool, item_id.clone())
            .await
            .map_err(|e| JobError::new(format!("load media item: {e}")))?;
        let lid = item.library_id.clone();
        let c = probe_counters_for(&self.counters, &lid);
        if tracked {
            if generation != c.generation.load(Ordering::Relaxed) {
                // A newer scan reset the counters — this job is stale. The reset
                // zeroed pending_jobs for the new run, so this old task must not
                // decrement it or finalize the new run.
                return Ok(JobOutcome {
                    summary: Some("skipped — superseded by a newer scan".to_owned()),
                });
            }
            if ctx.is_cancelled() {
                finish_probe_job(&self.counters, &lid, &self.write_actor).await;
                return Ok(JobOutcome {
                    summary: Some("probe cancelled".to_owned()),
                });
            }
        }

        let input = ProbeInput {
            library_id: lid.clone(),
            item_id: item.id.clone(),
            path: item.path.clone(),
            mtime: item.mtime,
            size: item.size,
        };
        let outcome = self
            .probe_input(input, ctx.cancel.cancellation_token())
            .await;

        if !tracked {
            return match outcome {
                ProbeOutcome::Probed => Ok(JobOutcome {
                    summary: Some("probed".to_owned()),
                }),
                ProbeOutcome::AlreadyFresh => Ok(JobOutcome {
                    summary: Some("already fresh".to_owned()),
                }),
                ProbeOutcome::Failed(failure) => Err(JobError::new(failure.reason)),
                ProbeOutcome::Cancelled => Ok(JobOutcome {
                    summary: Some("probe cancelled".to_owned()),
                }),
            };
        }

        // A cancelled probe is not a failure: a later pass retries the item.
        if matches!(&outcome, ProbeOutcome::Cancelled) {
            finish_probe_job(&self.counters, &lid, &self.write_actor).await;
            return Ok(JobOutcome {
                summary: Some("probe cancelled".to_owned()),
            });
        }
        match &outcome {
            ProbeOutcome::Probed => {
                c.probed.fetch_add(1, Ordering::Relaxed);
            }
            ProbeOutcome::AlreadyFresh => {
                c.already_fresh.fetch_add(1, Ordering::Relaxed);
            }
            ProbeOutcome::Failed(failure) => {
                c.failed.fetch_add(1, Ordering::Relaxed);
                tracing::warn!(
                    item_id = %failure.item_id,
                    path = %failure.path,
                    error = %failure.reason,
                    "probe failed"
                );
            }
            // Unreachable (early return above); required for exhaustiveness.
            ProbeOutcome::Cancelled => {}
        }

        let done = c.total_processed.fetch_add(1, Ordering::Relaxed) + 1;
        let total = c.enqueued_total.load(Ordering::Relaxed);
        let interval = crate::util::progress_interval(done);
        if (done.is_multiple_of(interval) || done >= total)
            && self.events.is_some()
            && let Some(bus) = &self.events
        {
            bus.publish(&ProbeBatchProgress {
                library_id: lid.clone(),
                done,
                total,
                probed: c.probed.load(Ordering::Relaxed),
                already_fresh: c.already_fresh.load(Ordering::Relaxed),
                failed: c.failed.load(Ordering::Relaxed),
            })
            .await;
        }
        finish_probe_job(&self.counters, &lid, &self.write_actor).await;

        match outcome {
            ProbeOutcome::Probed => Ok(JobOutcome {
                summary: Some("probed".to_owned()),
            }),
            ProbeOutcome::AlreadyFresh => Ok(JobOutcome {
                summary: Some("already fresh".to_owned()),
            }),
            ProbeOutcome::Failed(failure) => Err(JobError::new(failure.reason)),
            ProbeOutcome::Cancelled => Ok(JobOutcome {
                summary: Some("probe cancelled".to_owned()),
            }),
        }
    }

    /// Probe a batch in parallel, skipping items whose stored probe data is newer
    /// than the file's mtime. All items must belong to one library: progress
    /// events report the first input's `library_id`. Failures are counted, never
    /// propagated.
    pub async fn probe_batch(&self, items: &[ProbeInput]) -> ProbeBatchReport {
        if items.is_empty() {
            return ProbeBatchReport::default();
        }
        let batch_library_id = items[0].library_id.clone();

        let mut handles = Vec::with_capacity(items.len());

        for input in items {
            let probe = self.clone();
            let cancel = self.shutdown_token();
            let input = input.clone();
            handles.push(tokio::spawn(async move {
                probe.probe_input(input, cancel).await
            }));
        }

        let mut report = ProbeBatchReport::default();

        // Per-item progress for small batches, throttled for larger ones.
        let mut done = 0usize;

        for (input, handle) in items.iter().zip(handles) {
            match handle.await {
                Ok(ProbeOutcome::Probed) => report.probed += 1,
                Ok(ProbeOutcome::AlreadyFresh) => report.already_fresh += 1,
                Ok(ProbeOutcome::Failed(f)) => {
                    report.failed += 1;
                    tracing::warn!(
                        item_id = %f.item_id,
                        path = %f.path,
                        error = %f.reason,
                        "probe failed"
                    );
                    report.failures.push(f);
                }
                // Shutdown stopped this probe: neither probed nor failed.
                Ok(ProbeOutcome::Cancelled) => {}
                Err(_) => {
                    // Report the panic with the input's identity.
                    report.failed += 1;
                    tracing::warn!(
                        item_id = %input.item_id,
                        path = %input.path,
                        "probe task panicked"
                    );
                    report.failures.push(ProbeFailure {
                        item_id: input.item_id.clone(),
                        path: input.path.clone(),
                        reason: "probe task panicked".into(),
                    });
                }
            }
            done += 1;

            let interval = crate::util::progress_interval(done as u64);
            if ((done as u64).is_multiple_of(interval) || done == items.len())
                && let Some(bus) = &self.events
            {
                bus.publish(&ProbeBatchProgress {
                    library_id: batch_library_id.clone(),
                    done: done as u64,
                    total: items.len() as u64,
                    probed: report.probed as u64,
                    already_fresh: report.already_fresh as u64,
                    failed: report.failed as u64,
                })
                .await;
            }
        }
        report
    }
}

/// Outcome of a single probe attempt.
pub enum ProbeOutcome {
    Probed,
    AlreadyFresh,
    Failed(ProbeFailure),
    /// Shutdown or a job cancel stopped the probe; a later pass retries it.
    Cancelled,
}

/// Probe a single file, respecting the freshness check and per-probe timeout.
async fn probe_one(
    pool: &SqlitePool,
    runner: &dyn ProbeRunner,
    input: &ProbeInput,
    per_timeout: Duration,
    write_actor: &WriteActorHandle,
    cancel: &tokio_util::sync::CancellationToken,
) -> ProbeOutcome {
    // The file hasn't changed since it was last probed — skip.
    if let Ok(Some(existing)) =
        models::technical_info::find_optional_by_media_item_id(pool, input.item_id.clone()).await
        && input.mtime <= existing.updated_at
    {
        return ProbeOutcome::AlreadyFresh;
    }

    // The runner enforces `per_timeout` itself so it can reap its child; this
    // outer bound is a net for an injected runner that ignores the hint.
    let budget =
        per_timeout.saturating_add(mariner_media::process::DEFAULT_STOP_POLICY.worst_case());
    let probe_result = match tokio::time::timeout(
        budget,
        runner.probe_managed(Path::new(&input.path), cancel, per_timeout),
    )
    .await
    {
        Ok(result) => result,
        Err(_) => Err(mariner_media::probe::ProbeError::TimedOut(per_timeout)),
    };
    // ffprobe leaves file-backed pages that cgroup memory accounting counts —
    // drop them so a full-library pass doesn't inflate resident memory.
    mariner_media::util::drop_file_page_cache(Path::new(&input.path));

    match probe_result {
        Ok(probed) => {
            let (tx, rx) = oneshot::channel();
            if write_actor
                .send_low(WriteCommand::ProbeItem {
                    item_id: input.item_id.clone(),
                    library_id: input.library_id.clone(),
                    probed: Box::new(probed),
                    source_mtime: input.mtime,
                    source_size: input.size,
                    probe_version: mariner_types::PROBE_VERSION,
                    reply: tx,
                })
                .await
                .is_err()
            {
                return ProbeOutcome::Failed(ProbeFailure {
                    item_id: input.item_id.clone(),
                    path: input.path.clone(),
                    reason: "write actor not running".into(),
                });
            }
            match rx.await {
                Ok(Ok(_)) => ProbeOutcome::Probed,
                Ok(Err(e)) => ProbeOutcome::Failed(ProbeFailure {
                    item_id: input.item_id.clone(),
                    path: input.path.clone(),
                    reason: format!("store failed: {e}"),
                }),
                Err(_) => ProbeOutcome::Failed(ProbeFailure {
                    item_id: input.item_id.clone(),
                    path: input.path.clone(),
                    reason: "write actor disconnected".into(),
                }),
            }
        }
        Err(mariner_media::probe::ProbeError::Cancelled) => ProbeOutcome::Cancelled,
        Err(e) => {
            let reason = e.to_string();
            // A terminal verdict is a statement about the file. Environmental
            // faults (missing binary, timeout) leave the item pending so an
            // on-demand read or a later scan can retry.
            if super::probe_state::is_terminal_probe_error(&e) {
                match models::probe_state::record_probe_failure(
                    pool,
                    write_actor,
                    input.item_id.clone(),
                    input.mtime,
                    input.size,
                    mariner_types::PROBE_VERSION,
                    &reason,
                )
                .await
                {
                    Ok(state) => tracing::warn!(
                        item_id = %input.item_id,
                        attempts = state.attempt_count,
                        error = %reason,
                        "probe verdict recorded"
                    ),
                    Err(error) => tracing::warn!(
                        item_id = %input.item_id,
                        error = %error,
                        "probe verdict write failed"
                    ),
                }
            } else {
                tracing::warn!(
                    item_id = %input.item_id,
                    error = %reason,
                    "probe failed without a file verdict; item stays pending"
                );
            }
            ProbeOutcome::Failed(ProbeFailure {
                item_id: input.item_id.clone(),
                path: input.path.clone(),
                reason,
            })
        }
    }
}

/// Probe runners shared with enrichment tests via `pub(crate)`.
///
/// Always succeeds with fixed technical data.
#[cfg(test)]
pub(crate) struct OkProbeRunner {
    pub calls: std::sync::atomic::AtomicUsize,
}

#[cfg(test)]
#[async_trait::async_trait]
impl ProbeRunner for OkProbeRunner {
    async fn probe(
        &self,
        _path: &Path,
    ) -> Result<mariner_media::probe::ProbedTechnicalInfo, mariner_media::probe::ProbeError> {
        use std::sync::atomic::Ordering;
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(mariner_media::probe::ProbedTechnicalInfo {
            container: Some("matroska,webm".into()),
            video_codec: Some("h264".into()),
            audio_codec: Some("aac".into()),
            video_profile: None,
            video_pix_fmt: None,
            color_transfer: None,
            color_primaries: None,
            color_space: None,
            color_range: None,
            mastering_display: None,
            max_content_light_level: None,
            max_frame_average_light_level: None,
            dolby_vision_profile: None,
            dolby_vision_level: None,
            audio_channels: Some(2),
            audio_sample_rate: None,
            resolution_width: Some(1920),
            resolution_height: Some(1080),
            video_frame_rate: None,
            duration_seconds: Some(5400.0),
            audio_tracks: vec![mariner_media::probe::ProbedAudioTrack {
                track_index: 1,
                codec: Some("aac".into()),
                language: Some("ara".into()),
                channels: Some(2),
            }],
            subtitle_tracks: vec![],
            chapters: vec![],
        })
    }
}

/// Probe runner that always fails (simulates missing ffprobe / unreadable file).
#[cfg(test)]
pub(crate) struct FailingProbeRunner;

#[cfg(test)]
#[async_trait::async_trait]
impl ProbeRunner for FailingProbeRunner {
    async fn probe(
        &self,
        _path: &Path,
    ) -> Result<mariner_media::probe::ProbedTechnicalInfo, mariner_media::probe::ProbeError> {
        Err(mariner_media::probe::ProbeError::FfprobeNotFound(
            "ffprobe".into(),
        ))
    }
}

/// Probe runner that simulates ffprobe running and rejecting the file itself.
#[cfg(test)]
pub(crate) struct UnprobeableFileRunner;

#[cfg(test)]
#[async_trait::async_trait]
impl ProbeRunner for UnprobeableFileRunner {
    async fn probe(
        &self,
        _path: &Path,
    ) -> Result<mariner_media::probe::ProbedTechnicalInfo, mariner_media::probe::ProbeError> {
        Err(mariner_media::probe::ProbeError::FfprobeFailed {
            status: "exit status: 1".into(),
            stderr: "invalid data".into(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::test_support;
    use mariner_db::models::LibraryType;
    use mariner_db::models::media_item;
    use mariner_db::models::{PipelineStatus, library};
    use mariner_media::probe::{ProbeError, ProbedTechnicalInfo};
    use std::sync::Arc;
    use std::sync::atomic::AtomicUsize;
    use std::time::Duration;
    use tempfile::TempDir;

    async fn setup_item(
        handle: &mariner_db::write_actor::WriteActorHandle,
        dir: &TempDir,
        filename: &str,
    ) -> (LibraryId, media_item::MediaItem) {
        let t = test_support::now_secs();
        let lib = test_support::seed_library(
            handle,
            &format!("test-{}", filename),
            LibraryType::Movie,
            "",
        )
        .await;

        let file_path = dir.path().join(filename);
        std::fs::write(&file_path, b"test content").expect("write test file");
        let meta = std::fs::metadata(&file_path).expect("metadata");

        let item = media_item::insert(
            handle,
            &models::NewMediaItem::builder()
                .library_id(lib.id.clone())
                .path(file_path.to_string_lossy().to_string())
                .size(meta.len() as i64)
                .mtime(
                    meta.modified()
                        .unwrap()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap()
                        .as_secs() as i64,
                )
                .season_id(None)
                .episode_number(None)
                .album_id(None)
                .track_number(None)
                .created_at(t)
                .updated_at(t)
                .build()
                .unwrap(),
        )
        .await
        .expect("insert media item");

        (lib.id, item)
    }

    async fn seed_library_items(
        pool: &SqlitePool,
        handle: &mariner_db::write_actor::WriteActorHandle,
        name: &str,
        count: usize,
    ) -> (LibraryId, Vec<media_item::MediaItem>) {
        let lib = test_support::seed_library(handle, name, LibraryType::Movie, "").await;
        let t = test_support::now_secs();
        let items: Vec<models::NewMediaItem> = (0..count)
            .map(|i| {
                models::NewMediaItem::builder()
                    .library_id(lib.id.clone())
                    .path(format!("/{name}/{i:05}.mkv"))
                    .size(1_024)
                    .mtime(t)
                    .season_id(None)
                    .episode_number(None)
                    .album_id(None)
                    .track_number(None)
                    .created_at(t)
                    .updated_at(t)
                    .build()
                    .expect("valid NewMediaItem")
            })
            .collect();
        let inserted = media_item::insert_batch(handle, &items)
            .await
            .expect("batch insert media items");
        let mut result = Vec::with_capacity(inserted.len());
        for row in inserted {
            let item = media_item::find_by_id(pool, row.id)
                .await
                .expect("load inserted item");
            result.push(item);
        }
        (lib.id, result)
    }

    async fn start_bulk_run(
        svc: &ProbeService,
        handle: &mariner_db::write_actor::WriteActorHandle,
        lib_id: &LibraryId,
        count: usize,
    ) -> usize {
        svc.note_run_started(lib_id);
        handle
            .update(
                mariner_db::write_actor::WritePriority::Low,
                mariner_db::write_actor::TableName::Libraries,
                vec!["probe_status", "probe_done", "probe_total", "probe_failed"],
                vec![
                    mariner_db::write_actor::SqlValue::text("running"),
                    mariner_db::write_actor::SqlValue::integer(0),
                    mariner_db::write_actor::SqlValue::integer(count as i64),
                    mariner_db::write_actor::SqlValue::integer(0),
                ],
                vec!["id"],
                vec![mariner_db::write_actor::SqlValue::text(lib_id.as_str())],
            )
            .await
            .expect("stamp probe running");
        let snapshot_at = test_support::now_secs();
        let accepted = svc.enqueue_scan_run(lib_id, count, snapshot_at).await;
        svc.seal_run(lib_id).await;
        accepted
    }

    #[tokio::test]
    async fn empty_batch_returns_zeros() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let svc = ProbeService::new_for_test(pool, 1, handle).await;
        let report = svc.probe_batch(&[]).await;
        assert_eq!(report.probed, 0);
        assert_eq!(report.already_fresh, 0);
        assert_eq!(report.failed, 0);
    }

    #[tokio::test]
    async fn single_item_probed_and_stored() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let dir = TempDir::new().expect("temp dir");
        let (lib_id, item) = setup_item(&handle, &dir, "movie.mkv").await;

        let svc = ProbeService::new_for_test(pool.clone(), 1, handle)
            .await
            .with_runner(Arc::new(OkProbeRunner {
                calls: AtomicUsize::new(0),
            }));
        let report = svc
            .probe_batch(&[ProbeInput {
                library_id: lib_id,
                item_id: item.id.clone(),
                path: item.path.clone(),
                mtime: item.mtime,
                size: item.size,
            }])
            .await;

        assert_eq!(report.probed, 1);
        assert_eq!(report.already_fresh, 0);
        assert_eq!(report.failed, 0);

        let stored = models::technical_info::find_optional_by_media_item_id(&pool, item.id)
            .await
            .expect("query");
        assert!(stored.is_some(), "probe row should exist");
    }

    #[tokio::test]
    async fn fresh_item_is_skipped_on_rerun() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let dir = TempDir::new().expect("temp dir");
        let (lib_id, item) = setup_item(&handle, &dir, "movie.mkv").await;

        let svc = ProbeService::new_for_test(pool.clone(), 1, handle)
            .await
            .with_runner(Arc::new(OkProbeRunner {
                calls: AtomicUsize::new(0),
            }));

        let first = svc
            .probe_batch(&[ProbeInput {
                library_id: lib_id.clone(),
                item_id: item.id.clone(),
                path: item.path.clone(),
                mtime: item.mtime,
                size: item.size,
            }])
            .await;
        assert_eq!(first.probed, 1);

        // mtime unchanged — the freshness guard skips it.
        let second = svc
            .probe_batch(&[ProbeInput {
                library_id: lib_id,
                item_id: item.id,
                path: item.path.clone(),
                mtime: item.mtime,
                size: item.size,
            }])
            .await;
        assert_eq!(second.already_fresh, 1);
        assert_eq!(second.probed, 0);
        assert_eq!(second.failed, 0);
    }

    #[tokio::test]
    async fn batch_publishes_probe_progress_events() {
        use crate::events::{EventSubscriber, ProbeBatchProgress};
        use std::sync::Mutex;

        // Captures the final `ProbeBatchProgress`.
        #[derive(Clone)]
        struct Capture {
            last: Arc<Mutex<Option<ProbeBatchProgress>>>,
        }

        #[async_trait::async_trait]
        impl EventSubscriber for Capture {
            fn interested_in(&self, event: &dyn crate::events::DomainEvent) -> bool {
                event.event_name() == ProbeBatchProgress::EVENT_NAME
            }

            async fn handle(&self, event: &dyn crate::events::DomainEvent) {
                let progress = event
                    .as_any()
                    .downcast_ref::<ProbeBatchProgress>()
                    .expect("downcast");
                *self.last.lock().unwrap() = Some(progress.clone());
            }
        }

        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let dir = TempDir::new().expect("temp dir");
        let (lib_id, item) = setup_item(&handle, &dir, "movie.mkv").await;

        let mut bus = EventBus::new();
        let capture = Capture {
            last: Arc::new(Mutex::new(None)),
        };
        bus.subscribe(capture.clone());

        let svc = ProbeService::new_for_test(pool.clone(), 1, handle)
            .await
            .with_runner(Arc::new(OkProbeRunner {
                calls: AtomicUsize::new(0),
            }))
            .with_events(bus);

        let report = svc
            .probe_batch(&[ProbeInput {
                library_id: lib_id.clone(),
                item_id: item.id,
                path: item.path.clone(),
                mtime: item.mtime,
                size: item.size,
            }])
            .await;

        assert_eq!(report.probed, 1);

        let last = capture.last.lock().unwrap();
        let progress = last.as_ref().expect("probe progress event published");
        assert_eq!(progress.library_id, lib_id);
        assert_eq!(progress.done, 1);
        assert_eq!(progress.total, 1);
        assert_eq!(progress.probed, 1);
        assert_eq!(progress.failed, 0);
    }

    #[tokio::test]
    async fn stale_mtime_triggers_reprobe() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let dir = TempDir::new().expect("temp dir");
        let (lib_id, item) = setup_item(&handle, &dir, "movie.mkv").await;

        let svc = ProbeService::new_for_test(pool.clone(), 1, handle)
            .await
            .with_runner(Arc::new(OkProbeRunner {
                calls: AtomicUsize::new(0),
            }));

        svc.probe_batch(&[ProbeInput {
            library_id: lib_id.clone(),
            item_id: item.id.clone(),
            path: item.path.clone(),
            mtime: item.mtime,
            size: item.size,
        }])
        .await;

        // Sleep so the new mtime is unambiguously later than the probe row.
        tokio::time::sleep(Duration::from_secs(2)).await;

        // Touch the file and bump the DB mtime so the probe row goes stale.
        std::fs::write(dir.path().join("movie.mkv"), b"changed").expect("touch");
        let new_meta = std::fs::metadata(dir.path().join("movie.mkv")).expect("meta");
        let new_mtime = new_meta
            .modified()
            .unwrap()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64;
        let item_size = media_item::find_by_id(&pool, item.id.clone())
            .await
            .expect("find")
            .size;
        media_item::update_size_mtime(
            &pool,
            &db.handle,
            &media_item::UpdateSizeMtime {
                id: item.id.clone(),
                size: item_size,
                mtime: new_mtime,
            },
        )
        .await
        .expect("update mtime");

        let second = svc
            .probe_batch(&[ProbeInput {
                library_id: lib_id,
                item_id: item.id,
                path: item.path,
                mtime: new_mtime,
                size: item_size,
            }])
            .await;
        assert_eq!(second.probed, 1);
        assert_eq!(second.already_fresh, 0);
    }

    #[tokio::test]
    async fn probe_failure_is_counted_not_propagated() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let dir = TempDir::new().expect("temp dir");
        let (lib_id, item) = setup_item(&handle, &dir, "movie.mkv").await;

        let svc = ProbeService::new_for_test(pool.clone(), 1, handle)
            .await
            .with_runner(Arc::new(UnprobeableFileRunner));
        let report = svc
            .probe_batch(&[ProbeInput {
                library_id: lib_id,
                item_id: item.id.clone(),
                path: item.path.clone(),
                mtime: item.mtime,
                size: item.size,
            }])
            .await;

        assert_eq!(report.probed, 0);
        assert_eq!(report.already_fresh, 0);
        assert_eq!(report.failed, 1);
        assert_eq!(report.failures.len(), 1, "failure detail captured");
        let failure = &report.failures[0];
        assert_eq!(failure.item_id, item.id);
        assert_eq!(failure.path, item.path);
        assert!(
            failure.reason.contains("ffprobe"),
            "reason should name the failing probe, got: {}",
            failure.reason
        );

        let stored = models::technical_info::find_optional_by_media_item_id(&pool, item.id.clone())
            .await
            .expect("query");
        assert!(stored.is_none(), "failed probe must not write a row");

        let verdict = models::probe_state::find_by_media_item_id(&pool, item.id)
            .await
            .expect("query verdict")
            .expect("failed probe records its verdict");
        assert_eq!(verdict.state, models::probe_state::ProbeState::Failed);
        assert_eq!(verdict.attempt_count, 1);
        assert_eq!(verdict.source_mtime, item.mtime);
    }

    #[tokio::test]
    async fn environmental_probe_failure_leaves_the_item_pending() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let dir = TempDir::new().expect("temp dir");
        let (lib_id, item) = setup_item(&handle, &dir, "movie.mkv").await;

        let svc = ProbeService::new_for_test(pool.clone(), 1, handle)
            .await
            .with_runner(Arc::new(FailingProbeRunner));
        let report = svc
            .probe_batch(&[ProbeInput {
                library_id: lib_id,
                item_id: item.id.clone(),
                path: item.path.clone(),
                mtime: item.mtime,
                size: item.size,
            }])
            .await;

        assert_eq!(report.failed, 1);
        assert!(
            models::probe_state::find_by_media_item_id(&pool, item.id)
                .await
                .expect("query verdict")
                .is_none(),
            "an environmental failure must not become a terminal file verdict"
        );
    }

    #[tokio::test]
    async fn retain_retryable_is_the_scan_gate() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let dir = TempDir::new().expect("temp dir");
        let svc = ProbeService::new_for_test(pool.clone(), 1, handle.clone()).await;

        let (_, unprobed) = setup_item(&handle, &dir, "unprobed.mkv").await;
        let (_, terminal) = setup_item(&handle, &dir, "terminal.mkv").await;
        let (_, backoff) = setup_item(&handle, &dir, "backoff.mkv").await;
        let (_, changed) = setup_item(&handle, &dir, "changed.mkv").await;

        for _ in 0..3 {
            models::probe_state::record_probe_failure(
                &pool,
                &handle,
                terminal.id.clone(),
                terminal.mtime,
                terminal.size,
                mariner_types::PROBE_VERSION,
                "corrupt",
            )
            .await
            .expect("terminal failure");
        }
        models::probe_state::record_probe_failure(
            &pool,
            &handle,
            backoff.id.clone(),
            backoff.mtime,
            backoff.size,
            mariner_types::PROBE_VERSION,
            "corrupt",
        )
        .await
        .expect("backoff failure");
        models::probe_state::record_probe_failure(
            &pool,
            &handle,
            changed.id.clone(),
            changed.mtime,
            changed.size,
            mariner_types::PROBE_VERSION,
            "corrupt",
        )
        .await
        .expect("changed failure");
        let changed = media_item::update_size_mtime(
            &pool,
            &handle,
            &media_item::UpdateSizeMtime {
                id: changed.id.clone(),
                size: changed.size + 1,
                mtime: changed.mtime + 1,
            },
        )
        .await
        .expect("replace file");

        let kept = svc
            .retain_retryable(vec![
                unprobed.clone(),
                terminal.clone(),
                backoff.clone(),
                changed.clone(),
            ])
            .await;
        let kept_ids: Vec<ItemId> = kept.iter().map(|item| item.id.clone()).collect();
        assert!(
            kept_ids.contains(&unprobed.id),
            "an unprobed item must be retried"
        );
        assert!(
            !kept_ids.contains(&terminal.id),
            "a spent budget must stop scans"
        );
        assert!(
            !kept_ids.contains(&backoff.id),
            "a recent failure is still in backoff"
        );
        assert!(
            kept_ids.contains(&changed.id),
            "a replaced file starts a fresh budget"
        );
    }

    #[tokio::test]
    async fn batch_mixed_outcomes_are_counted_correctly() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let dir = TempDir::new().expect("temp dir");

        // A has no prior data and will be probed.
        let (lib_a, item_a) = setup_item(&handle, &dir, "a.mkv").await;

        // B is probed once first, so it comes back fresh.
        let (lib_b, item_b) = setup_item(&handle, &dir, "b.mkv").await;
        let svc = ProbeService::new_for_test(pool.clone(), 2, handle.clone())
            .await
            .with_runner(Arc::new(OkProbeRunner {
                calls: AtomicUsize::new(0),
            }));
        svc.probe_batch(&[ProbeInput {
            library_id: lib_b.clone(),
            item_id: item_b.id.clone(),
            path: item_b.path.clone(),
            mtime: item_b.mtime,
            size: item_b.size,
        }])
        .await;

        // C goes through the failing runner.
        let (lib_c, item_c) = setup_item(&handle, &dir, "c.mkv").await;
        let failing_svc = ProbeService::new_for_test(pool.clone(), 1, handle)
            .await
            .with_runner(Arc::new(FailingProbeRunner));

        let report_ab = svc
            .probe_batch(&[
                ProbeInput {
                    library_id: lib_a,
                    item_id: item_a.id,
                    path: item_a.path.clone(),
                    mtime: item_a.mtime,
                    size: item_a.size,
                },
                ProbeInput {
                    library_id: lib_b,
                    item_id: item_b.id,
                    path: item_b.path,
                    mtime: item_b.mtime,
                    size: item_b.size,
                },
            ])
            .await;
        assert_eq!(report_ab.probed, 1, "A probed, B fresh");
        assert_eq!(report_ab.already_fresh, 1);
        assert_eq!(report_ab.failed, 0);

        let report_c = failing_svc
            .probe_batch(&[ProbeInput {
                library_id: lib_c,
                item_id: item_c.id.clone(),
                path: item_c.path.clone(),
                mtime: item_c.mtime,
                size: item_c.size,
            }])
            .await;
        assert_eq!(report_c.failed, 1);
        assert_eq!(report_c.failures.len(), 1, "failure detail captured");
        assert_eq!(report_c.failures[0].item_id, item_c.id);
        assert_eq!(report_c.failures[0].path, item_c.path);
    }

    #[tokio::test]
    async fn parallel_execution_is_faster_than_serial() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let dir = TempDir::new().expect("temp dir");

        // 4 items, each probe sleeping 100ms.
        struct SlowProbeRunner;
        #[async_trait::async_trait]
        impl ProbeRunner for SlowProbeRunner {
            async fn probe(&self, _path: &Path) -> Result<ProbedTechnicalInfo, ProbeError> {
                tokio::time::sleep(Duration::from_millis(100)).await;
                Ok(ProbedTechnicalInfo {
                    container: Some("mkv".into()),
                    video_codec: None,
                    audio_codec: None,
                    resolution_width: None,
                    resolution_height: None,
                    video_frame_rate: None,
                    duration_seconds: None,
                    ..ProbedTechnicalInfo::default()
                })
            }
        }

        let mut inputs = Vec::new();
        for i in 1..=4 {
            let (lib_id, item) = setup_item(&handle, &dir, &format!("slow{}.mkv", i)).await;
            inputs.push(ProbeInput {
                library_id: lib_id,
                item_id: item.id,
                path: item.path,
                mtime: item.mtime,
                size: item.size,
            });
        }

        // Concurrency 1: 4 × 100ms ≈ 400ms.
        let serial_svc = ProbeService::new_for_test(pool.clone(), 1, handle.clone())
            .await
            .with_runner(Arc::new(SlowProbeRunner));
        let t0 = std::time::Instant::now();
        serial_svc.probe_batch(&inputs).await;
        let serial_dur = t0.elapsed();
        assert!(
            serial_dur >= Duration::from_millis(350),
            "serial should be ~400ms, got {:?}",
            serial_dur
        );

        // Concurrency 4: 1 × 100ms ≈ 100ms.
        let parallel_svc = ProbeService::new_for_test(pool.clone(), 4, handle)
            .await
            .with_runner(Arc::new(SlowProbeRunner));
        let t0 = std::time::Instant::now();
        parallel_svc.probe_batch(&inputs).await;
        let parallel_dur = t0.elapsed();
        assert!(
            parallel_dur < Duration::from_millis(200),
            "parallel should be ~100ms, got {:?}",
            parallel_dur
        );
        assert!(
            parallel_dur < serial_dur / 2,
            "parallel ({:?}) must be less than half of serial ({:?})",
            parallel_dur,
            serial_dur
        );
    }

    /// Wire the real `probe` job into a started queue (clones share the slot).
    async fn with_queue(
        db: &crate::test_support::TestDb,
        svc: ProbeService,
    ) -> (ProbeService, crate::services::QueueService) {
        let queue = crate::services::ops::jobs::start_test_queue(
            vec![
                crate::services::ops::jobs::scheduler::probe_job(svc.clone()),
                crate::services::ops::jobs::scheduler::probe_scan_job(svc.clone()),
            ],
            db,
        )
        .await;
        (svc.with_queue(queue.clone()), queue)
    }

    async fn wait_job_status(
        queue: &crate::services::QueueService,
        kind: &str,
        status: crate::JobStatus,
    ) -> crate::JobId {
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            let (rows, _) = queue
                .list(mariner_db::models::job::JobFilter {
                    kind: Some(kind.to_owned()),
                    ..mariner_db::models::job::JobFilter::default()
                })
                .await
                .expect("list jobs");
            if let Some(row) = rows.iter().find(|row| row.status == status) {
                return row.id.clone();
            }
            assert!(
                tokio::time::Instant::now() <= deadline,
                "no {kind} job reached {status:?}"
            );
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    }

    /// A tracked run lands on 'done' with its final probe counters.
    #[tokio::test]
    async fn queue_stamps_probe_done_after_run() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let dir = TempDir::new().expect("temp dir");
        let (lib_id, item) = setup_item(&handle, &dir, "movie.mkv").await;

        let svc = ProbeService::new_for_test(pool.clone(), 1, handle.clone())
            .await
            .with_runner(Arc::new(OkProbeRunner {
                calls: AtomicUsize::new(0),
            }));
        let (svc, _queue) = with_queue(&db, svc).await;

        // The orchestrator's sequence: note_run_started, 'running' write with the
        // item total, then enqueue.
        svc.note_run_started(&lib_id);
        handle
            .update(
                mariner_db::write_actor::WritePriority::Low,
                mariner_db::write_actor::TableName::Libraries,
                vec!["probe_status", "probe_total"],
                vec![
                    mariner_db::write_actor::SqlValue::text("running"),
                    mariner_db::write_actor::SqlValue::integer(1),
                ],
                vec!["id"],
                vec![mariner_db::write_actor::SqlValue::text(lib_id.as_str())],
            )
            .await
            .expect("stamp running");
        svc.enqueue_scan_probes(vec![ProbeInput {
            library_id: lib_id.clone(),
            item_id: item.id.clone(),
            path: item.path.clone(),
            mtime: item.mtime,
            size: item.size,
        }])
        .await;
        svc.seal_run(&lib_id).await;

        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            let stored = library::find_by_id(&pool, lib_id.clone())
                .await
                .expect("find library");
            if stored.probe_status == PipelineStatus::Done {
                break;
            }
            assert!(
                tokio::time::Instant::now() <= deadline,
                "probe_status never reached done"
            );
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }

        let stored = library::find_by_id(&pool, lib_id.clone())
            .await
            .expect("find");
        assert_eq!(stored.probe_status, PipelineStatus::Done);
        assert_eq!(stored.probe_done, 1);
        assert_eq!(stored.probe_total, 1);
        assert_eq!(stored.probe_failed, 0);
        assert!(!svc.active(&lib_id), "run finalized → not busy");
    }

    /// Enqueue → run: the queued probe writes the technical-info row.
    #[tokio::test]
    async fn queue_runs_a_probe_and_stores_the_result() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let dir = TempDir::new().expect("temp dir");
        let (lib_id, item) = setup_item(&handle, &dir, "movie.mkv").await;

        let svc = ProbeService::new_for_test(pool.clone(), 1, handle)
            .await
            .with_runner(Arc::new(OkProbeRunner {
                calls: AtomicUsize::new(0),
            }));
        let (svc, queue) = with_queue(&db, svc).await;
        assert_eq!(
            svc.enqueue_probes(vec![ProbeInput {
                library_id: lib_id,
                item_id: item.id.clone(),
                path: item.path.clone(),
                mtime: item.mtime,
                size: item.size,
            }])
            .await,
            1
        );

        wait_job_status(&queue, JOB_KIND, crate::JobStatus::Succeeded).await;
        let stored = models::technical_info::find_optional_by_media_item_id(&pool, item.id)
            .await
            .expect("query");
        assert!(stored.is_some(), "queued probe must write the row");
    }

    /// A failed probe is a retryable job: the same row is reset and rerun.
    #[tokio::test]
    async fn a_failed_probe_is_retryable() {
        struct FlakyProbeRunner {
            calls: AtomicUsize,
        }
        #[async_trait::async_trait]
        impl ProbeRunner for FlakyProbeRunner {
            async fn probe(&self, _path: &Path) -> Result<ProbedTechnicalInfo, ProbeError> {
                let call = self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
                if call == 1 {
                    return Err(ProbeError::FfprobeNotFound("ffprobe".into()));
                }
                Ok(ProbedTechnicalInfo::default())
            }
        }

        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let dir = TempDir::new().expect("temp dir");
        let (lib_id, item) = setup_item(&handle, &dir, "movie.mkv").await;
        let svc = ProbeService::new_for_test(pool.clone(), 1, handle)
            .await
            .with_runner(Arc::new(FlakyProbeRunner {
                calls: AtomicUsize::new(0),
            }));
        let (svc, queue) = with_queue(&db, svc).await;
        svc.enqueue_probes(vec![ProbeInput {
            library_id: lib_id,
            item_id: item.id.clone(),
            path: item.path.clone(),
            mtime: item.mtime,
            size: item.size,
        }])
        .await;

        let id = wait_job_status(&queue, JOB_KIND, crate::JobStatus::Failed).await;
        queue.retry(&id, None, true).await.expect("retry");
        wait_job_status(&queue, JOB_KIND, crate::JobStatus::Succeeded).await;
        let stored = models::technical_info::find_optional_by_media_item_id(&pool, item.id.clone())
            .await
            .expect("query");
        assert!(stored.is_some(), "the retried probe must store the row");
        let verdict = models::probe_state::find_by_media_item_id(&pool, item.id)
            .await
            .expect("query verdict")
            .expect("retry records an ok verdict");
        assert_eq!(verdict.state, models::probe_state::ProbeState::Ok);
        assert_eq!(verdict.attempt_count, 0);
    }

    /// Cancelling a running probe records the verdict and drops the work.
    #[tokio::test]
    async fn cancelling_a_running_probe_records_cancelled() {
        struct BlockingProbeRunner {
            gate: Arc<tokio::sync::Semaphore>,
        }
        #[async_trait::async_trait]
        impl ProbeRunner for BlockingProbeRunner {
            async fn probe(&self, _path: &Path) -> Result<ProbedTechnicalInfo, ProbeError> {
                let _permit = self
                    .gate
                    .acquire()
                    .await
                    .map_err(|_| ProbeError::FfprobeNotFound("closed".into()))?;
                Ok(ProbedTechnicalInfo::default())
            }

            async fn probe_managed(
                &self,
                path: &Path,
                cancel: &tokio_util::sync::CancellationToken,
                _timeout: Duration,
            ) -> Result<ProbedTechnicalInfo, ProbeError> {
                // Honour the job token so a cancel unwinds promptly.
                tokio::select! {
                    _ = cancel.cancelled() => Err(ProbeError::Cancelled),
                    result = self.probe(path) => result,
                }
            }
        }

        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let dir = TempDir::new().expect("temp dir");
        let (lib_id, item) = setup_item(&handle, &dir, "movie.mkv").await;
        let gate = Arc::new(tokio::sync::Semaphore::new(0));
        let svc = ProbeService::new_for_test(pool.clone(), 1, handle)
            .await
            .with_runner(Arc::new(BlockingProbeRunner { gate: gate.clone() }));
        let (svc, queue) = with_queue(&db, svc).await;
        svc.enqueue_probes(vec![ProbeInput {
            library_id: lib_id,
            item_id: item.id.clone(),
            path: item.path.clone(),
            mtime: item.mtime,
            size: item.size,
        }])
        .await;

        let id = wait_job_status(&queue, JOB_KIND, crate::JobStatus::Running).await;
        queue.cancel(&id, None, true).await.expect("cancel");
        wait_job_status(&queue, JOB_KIND, crate::JobStatus::Cancelled).await;
    }

    /// Boot recovery: a `running` probe row left by a crash is claimed again
    /// and its item is probed.
    #[tokio::test]
    async fn boot_recovery_reruns_an_interrupted_probe() {
        use mariner_db::models::job as job_repo;

        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let dir = TempDir::new().expect("temp dir");
        let (lib_id, item) = setup_item(&handle, &dir, "movie.mkv").await;

        let svc = ProbeService::new_for_test(pool.clone(), 1, handle)
            .await
            .with_runner(Arc::new(OkProbeRunner {
                calls: AtomicUsize::new(0),
            }));
        let queue = crate::services::QueueService::new(
            pool.clone(),
            crate::services::ExecutorRegistry::from_jobs(vec![
                crate::services::ops::jobs::scheduler::probe_job(svc.clone()),
            ]),
        )
        .with_write_actor(db.handle.clone())
        .with_config(crate::services::QueueConfig {
            max_concurrent: 4,
            retry_base_seconds: 0,
        });
        let _svc = svc.with_queue(queue.clone());

        // Simulate a crash mid-probe: claim the row before the queue starts.
        let now = test_support::now_secs();
        let job = job_repo::insert(
            &db.handle,
            &job_repo::NewJob {
                id: crate::JobId::new(),
                kind: JOB_KIND.to_owned(),
                subject: Some(item.id.to_string()),
                config: serde_json::json!({"library_id": lib_id.to_string(), "generation": 0})
                    .to_string(),
                priority: 100,
                available_at: now,
                max_attempts: 0,
                max_interruptions: 2,
                dedupe_key: None,
                owner_user_id: None,
                created_at: now,
            },
        )
        .await
        .expect("insert job");
        job_repo::claim_next(&pool, &db.handle, &[JOB_KIND], now)
            .await
            .expect("claim")
            .expect("claimed");

        queue.start().await.expect("queue starts");
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            if let Ok(Some(_)) =
                models::technical_info::find_optional_by_media_item_id(&pool, item.id.clone()).await
            {
                break;
            }
            assert!(
                tokio::time::Instant::now() <= deadline,
                "recovered probe never stored the row"
            );
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        // The row can land before the job status finalizes, so poll for the
        // terminal status instead of assuming the two are synchronous.
        let recovered = loop {
            let row = queue.get(&job.id).await.expect("job row");
            if row.status == crate::JobStatus::Succeeded {
                break row;
            }
            assert!(
                tokio::time::Instant::now() <= deadline,
                "recovered probe never reached Succeeded: {:?}",
                row.status
            );
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        };
        assert_eq!(recovered.interruptions, 1);
    }

    /// A cancel landing between note_run_started and enqueue_scan_probes must
    /// finalize the run cancelled and queue no probe jobs.
    #[tokio::test]
    async fn cancel_between_start_and_enqueue_queues_nothing() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let dir = TempDir::new().expect("temp dir");
        let (lib_id, item) = setup_item(&handle, &dir, "movie.mkv").await;
        let svc = ProbeService::new_for_test(pool.clone(), 1, handle.clone())
            .await
            .with_runner(Arc::new(OkProbeRunner {
                calls: AtomicUsize::new(0),
            }));
        let (svc, queue) = with_queue(&db, svc).await;

        svc.note_run_started(&lib_id);
        handle
            .update(
                mariner_db::write_actor::WritePriority::Low,
                mariner_db::write_actor::TableName::Libraries,
                vec!["probe_status", "probe_total"],
                vec![
                    mariner_db::write_actor::SqlValue::text("running"),
                    mariner_db::write_actor::SqlValue::integer(1),
                ],
                vec!["id"],
                vec![mariner_db::write_actor::SqlValue::text(lib_id.as_str())],
            )
            .await
            .expect("stamp running");

        svc.cancel_run(&lib_id).await;
        assert_eq!(
            svc.enqueue_scan_probes(vec![ProbeInput {
                library_id: lib_id.clone(),
                item_id: item.id.clone(),
                path: item.path.clone(),
                mtime: item.mtime,
                size: item.size,
            }])
            .await,
            0,
            "a cancelled run must not enqueue new probe jobs"
        );
        let stored = library::find_by_id(&pool, lib_id.clone())
            .await
            .expect("find");
        assert_eq!(stored.probe_status, PipelineStatus::Cancelled);
        assert_eq!(stored.probe_done, 0);
        assert_eq!(stored.probe_total, 1);
        assert!(!svc.active(&lib_id));
        let (rows, _) = queue
            .list(mariner_db::models::job::JobFilter {
                kind: Some(JOB_KIND.to_owned()),
                ..mariner_db::models::job::JobFilter::default()
            })
            .await
            .expect("list jobs");
        assert!(rows.is_empty(), "no probe job should be created");
    }

    /// A scan-run probe cancelled while already claimed must still decrement
    /// `pending_jobs` and finalize the run as `cancelled`.
    #[tokio::test]
    async fn cancel_run_during_claimed_probe_finalizes_cancelled() {
        struct BlockingProbeRunner;
        #[async_trait::async_trait]
        impl ProbeRunner for BlockingProbeRunner {
            async fn probe(&self, _path: &Path) -> Result<ProbedTechnicalInfo, ProbeError> {
                tokio::time::sleep(Duration::from_secs(30)).await;
                Ok(ProbedTechnicalInfo::default())
            }

            async fn probe_managed(
                &self,
                path: &Path,
                cancel: &tokio_util::sync::CancellationToken,
                _timeout: Duration,
            ) -> Result<ProbedTechnicalInfo, ProbeError> {
                tokio::select! {
                    _ = cancel.cancelled() => Err(ProbeError::Cancelled),
                    result = self.probe(path) => result,
                }
            }
        }

        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let dir = TempDir::new().expect("temp dir");
        let (lib_id, item) = setup_item(&handle, &dir, "movie.mkv").await;
        let svc = ProbeService::new_for_test(pool.clone(), 1, handle.clone())
            .await
            .with_runner(Arc::new(BlockingProbeRunner));
        let (svc, queue) = with_queue(&db, svc).await;

        svc.note_run_started(&lib_id);
        handle
            .update(
                mariner_db::write_actor::WritePriority::Low,
                mariner_db::write_actor::TableName::Libraries,
                vec!["probe_status", "probe_total"],
                vec![
                    mariner_db::write_actor::SqlValue::text("running"),
                    mariner_db::write_actor::SqlValue::integer(1),
                ],
                vec!["id"],
                vec![mariner_db::write_actor::SqlValue::text(lib_id.as_str())],
            )
            .await
            .expect("stamp running");
        assert_eq!(
            svc.enqueue_scan_probes(vec![ProbeInput {
                library_id: lib_id.clone(),
                item_id: item.id.clone(),
                path: item.path.clone(),
                mtime: item.mtime,
                size: item.size,
            }])
            .await,
            1
        );
        let id = wait_job_status(&queue, JOB_KIND, crate::JobStatus::Running).await;

        svc.cancel_run(&lib_id).await;
        queue
            .cancel(&id, None, true)
            .await
            .expect("cancel running job");

        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let stored = library::find_by_id(&pool, lib_id.clone())
                .await
                .expect("find library");
            if stored.probe_status == PipelineStatus::Cancelled {
                break;
            }
            assert!(
                tokio::time::Instant::now() <= deadline,
                "probe_status never reached cancelled"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let stored = library::find_by_id(&pool, lib_id.clone())
            .await
            .expect("find");
        assert_eq!(stored.probe_done, 0);
        assert_eq!(stored.probe_total, 1);
        assert!(!svc.active(&lib_id));
    }

    /// Cancelling a tracked scan probe run cancels queued scan jobs, lets the
    /// in-flight probe finish, and finalizes the library as `cancelled`.
    #[tokio::test]
    async fn cancel_run_cancels_queued_scan_jobs_and_finalizes_cancelled() {
        struct GatedProbeRunner {
            started: Arc<tokio::sync::Semaphore>,
            gate: Arc<tokio::sync::Semaphore>,
        }
        #[async_trait::async_trait]
        impl ProbeRunner for GatedProbeRunner {
            async fn probe(&self, _path: &Path) -> Result<ProbedTechnicalInfo, ProbeError> {
                self.started.add_permits(1);
                let _permit = self.gate.acquire().await;
                Ok(ProbedTechnicalInfo::default())
            }
        }

        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let dir = TempDir::new().expect("temp dir");
        let (lib_id, item_a) = setup_item(&handle, &dir, "a.mkv").await;
        let item_b = media_item::insert(
            &handle,
            &models::NewMediaItem::builder()
                .library_id(lib_id.clone())
                .path(dir.path().join("b.mkv").to_string_lossy().to_string())
                .size(7)
                .mtime(1)
                .season_id(None)
                .episode_number(None)
                .album_id(None)
                .track_number(None)
                .created_at(item_a.created_at)
                .updated_at(item_a.updated_at)
                .build()
                .expect("item"),
        )
        .await
        .expect("insert second item");

        let started = Arc::new(tokio::sync::Semaphore::new(0));
        let gate = Arc::new(tokio::sync::Semaphore::new(0));
        let svc = ProbeService::new_for_test(pool.clone(), 1, handle.clone())
            .await
            .with_runner(Arc::new(GatedProbeRunner {
                started: started.clone(),
                gate: gate.clone(),
            }));
        let (svc, queue) = with_queue(&db, svc).await;

        svc.note_run_started(&lib_id);
        handle
            .update(
                mariner_db::write_actor::WritePriority::Low,
                mariner_db::write_actor::TableName::Libraries,
                vec!["probe_status", "probe_total"],
                vec![
                    mariner_db::write_actor::SqlValue::text("running"),
                    mariner_db::write_actor::SqlValue::integer(2),
                ],
                vec!["id"],
                vec![mariner_db::write_actor::SqlValue::text(lib_id.as_str())],
            )
            .await
            .expect("stamp running");
        let accepted = svc
            .enqueue_scan_probes(vec![
                ProbeInput {
                    library_id: lib_id.clone(),
                    item_id: item_a.id.clone(),
                    path: item_a.path.clone(),
                    mtime: item_a.mtime,
                    size: item_a.size,
                },
                ProbeInput {
                    library_id: lib_id.clone(),
                    item_id: item_b.id.clone(),
                    path: item_b.path.clone(),
                    mtime: item_b.mtime,
                    size: item_b.size,
                },
            ])
            .await;
        assert_eq!(accepted, 2);

        tokio::time::timeout(Duration::from_secs(5), started.acquire())
            .await
            .expect("first probe should start")
            .expect("semaphore open")
            .forget();

        svc.cancel_run(&lib_id).await;
        gate.add_permits(1);

        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let stored = library::find_by_id(&pool, lib_id.clone())
                .await
                .expect("find library");
            if stored.probe_status == PipelineStatus::Cancelled {
                break;
            }
            assert!(
                tokio::time::Instant::now() <= deadline,
                "probe_status never reached cancelled"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let stored = library::find_by_id(&pool, lib_id.clone())
            .await
            .expect("find");
        assert_eq!(stored.probe_done, 1, "in-flight probe finished");
        assert_eq!(stored.probe_total, 2, "queued probe was skipped");
        assert!(!svc.active(&lib_id));

        let (rows, _) = queue
            .list(mariner_db::models::job::JobFilter {
                kind: Some(JOB_KIND.to_owned()),
                ..mariner_db::models::job::JobFilter::default()
            })
            .await
            .expect("list jobs");
        assert!(
            rows.iter()
                .any(|row| row.status == crate::JobStatus::Cancelled),
            "queued scan probe job should be terminal cancelled"
        );
    }

    struct RecordingProbeRunner {
        paths: Arc<Mutex<Vec<String>>>,
    }

    #[async_trait::async_trait]
    impl ProbeRunner for RecordingProbeRunner {
        async fn probe(&self, path: &Path) -> Result<ProbedTechnicalInfo, ProbeError> {
            self.paths
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(path.to_string_lossy().into_owned());
            Ok(ProbedTechnicalInfo::default())
        }
    }

    async fn wait_library_probe_status(
        pool: &SqlitePool,
        lib_id: &LibraryId,
        status: PipelineStatus,
    ) -> library::Library {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
        loop {
            let stored = library::find_by_id(pool, lib_id.clone())
                .await
                .expect("find library");
            if stored.probe_status == status {
                return stored;
            }
            assert!(
                tokio::time::Instant::now() <= deadline,
                "probe_status never reached {status:?} (currently {:?})",
                stored.probe_status
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    #[tokio::test]
    async fn bulk_scan_job_pages_and_probes_every_candidate() {
        use std::collections::HashSet;

        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let (lib_id, items) = seed_library_items(&pool, &handle, "bulk-movies", 250).await;
        let paths = Arc::new(Mutex::new(Vec::new()));
        let svc = ProbeService::new_for_test(pool.clone(), 4, handle.clone())
            .await
            .with_runner(Arc::new(RecordingProbeRunner {
                paths: paths.clone(),
            }));
        let (svc, queue) = with_queue(&db, svc).await;

        assert_eq!(start_bulk_run(&svc, &handle, &lib_id, items.len()).await, 1);
        let stored = wait_library_probe_status(&pool, &lib_id, PipelineStatus::Done).await;
        assert_eq!(stored.probe_done, 250);
        assert_eq!(stored.probe_total, 250);
        assert_eq!(stored.probe_failed, 0);
        assert!(!svc.active(&lib_id));
        assert_eq!(
            svc.scan_candidate_count(&lib_id).await.expect("count"),
            0,
            "every candidate must be probed"
        );

        let seen = paths.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let unique: HashSet<String> = seen.iter().cloned().collect();
        assert_eq!(seen.len(), 250, "each candidate probed once across pages");
        assert_eq!(unique.len(), 250, "no duplicate probes");

        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        let scan_jobs = loop {
            let (scan_jobs, _) = queue
                .list(mariner_db::models::job::JobFilter {
                    kind: Some(SCAN_JOB_KIND.to_owned()),
                    ..mariner_db::models::job::JobFilter::default()
                })
                .await
                .expect("list scan jobs");
            if scan_jobs
                .iter()
                .any(|job| job.status == crate::JobStatus::Succeeded)
            {
                break scan_jobs;
            }
            assert!(
                tokio::time::Instant::now() <= deadline,
                "bulk scan job never reached Succeeded"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        };
        assert_eq!(scan_jobs.len(), 1, "one bulk job for the whole scan");
        assert_eq!(scan_jobs[0].status, crate::JobStatus::Succeeded);
        let (item_jobs, _) = queue
            .list(mariner_db::models::job::JobFilter {
                kind: Some(JOB_KIND.to_owned()),
                ..mariner_db::models::job::JobFilter::default()
            })
            .await
            .expect("list item jobs");
        assert!(
            item_jobs.is_empty(),
            "scan path must not create per-item jobs"
        );
    }

    #[tokio::test]
    async fn bulk_scan_cancel_stops_promptly_and_leaves_remaining_pending() {
        struct CancelableBlockingRunner {
            started: Arc<tokio::sync::Semaphore>,
            calls: Arc<AtomicUsize>,
        }
        #[async_trait::async_trait]
        impl ProbeRunner for CancelableBlockingRunner {
            async fn probe(&self, _path: &Path) -> Result<ProbedTechnicalInfo, ProbeError> {
                self.calls.fetch_add(1, Ordering::SeqCst);
                self.started.add_permits(1);
                tokio::time::sleep(Duration::from_secs(30)).await;
                Ok(ProbedTechnicalInfo::default())
            }

            async fn probe_managed(
                &self,
                path: &Path,
                cancel: &tokio_util::sync::CancellationToken,
                _timeout: Duration,
            ) -> Result<ProbedTechnicalInfo, ProbeError> {
                tokio::select! {
                    _ = cancel.cancelled() => Err(ProbeError::Cancelled),
                    result = self.probe(path) => result,
                }
            }
        }

        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let (lib_id, items) = seed_library_items(&pool, &handle, "cancel-movies", 20).await;
        let started = Arc::new(tokio::sync::Semaphore::new(0));
        let calls = Arc::new(AtomicUsize::new(0));
        let svc = ProbeService::new_for_test(pool.clone(), 1, handle.clone())
            .await
            .with_runner(Arc::new(CancelableBlockingRunner {
                started: started.clone(),
                calls: calls.clone(),
            }));
        let (svc, queue) = with_queue(&db, svc).await;
        assert_eq!(start_bulk_run(&svc, &handle, &lib_id, items.len()).await, 1);

        tokio::time::timeout(Duration::from_secs(5), started.acquire())
            .await
            .expect("probe should start")
            .expect("semaphore open")
            .forget();

        let cancel_started = std::time::Instant::now();
        svc.cancel_run(&lib_id).await;
        assert!(
            cancel_started.elapsed() < Duration::from_secs(3),
            "scan cancellation must return promptly"
        );
        let stored = wait_library_probe_status(&pool, &lib_id, PipelineStatus::Cancelled).await;
        assert!(stored.probe_done < stored.probe_total);
        assert!(!svc.active(&lib_id));

        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let (jobs, _) = queue
                .list(mariner_db::models::job::JobFilter {
                    kind: Some(SCAN_JOB_KIND.to_owned()),
                    ..mariner_db::models::job::JobFilter::default()
                })
                .await
                .expect("list scan jobs");
            if jobs
                .iter()
                .any(|job| job.status == crate::JobStatus::Cancelled)
            {
                break;
            }
            assert!(
                tokio::time::Instant::now() <= deadline,
                "bulk probe job never reached Cancelled"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let calls_after_cancel = calls.load(Ordering::SeqCst);
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(
            calls.load(Ordering::SeqCst),
            calls_after_cancel,
            "no probes start after cancellation"
        );
        assert!(
            svc.scan_candidate_count(&lib_id).await.expect("count") > 0,
            "cancelled candidates stay durably pending"
        );
    }

    #[tokio::test]
    async fn bulk_scan_resumes_pending_rows_after_restart_requeue() {
        use mariner_db::models::job as job_repo;

        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let (lib_id, items) = seed_library_items(&pool, &handle, "restart-movies", 5).await;
        let svc = ProbeService::new_for_test(pool.clone(), 2, handle.clone())
            .await
            .with_runner(Arc::new(OkProbeRunner {
                calls: AtomicUsize::new(0),
            }));

        // One item was already probed before the crash; the recovered job must
        // resume only the durable pending rows.
        let first = items[0].clone();
        let report = svc
            .probe_batch(&[ProbeInput {
                library_id: lib_id.clone(),
                item_id: first.id.clone(),
                path: first.path.clone(),
                mtime: first.mtime,
                size: first.size,
            }])
            .await;
        assert_eq!(report.probed, 1);

        let queue = crate::services::QueueService::new(
            pool.clone(),
            crate::services::ExecutorRegistry::from_jobs(vec![
                crate::services::ops::jobs::scheduler::probe_job(svc.clone()),
                crate::services::ops::jobs::scheduler::probe_scan_job(svc.clone()),
            ]),
        )
        .with_write_actor(db.handle.clone())
        .with_config(crate::services::QueueConfig {
            max_concurrent: 8,
            retry_base_seconds: 0,
        });
        let svc = svc.with_queue(queue.clone());

        let now = test_support::now_secs();
        let job = job_repo::insert(
            &db.handle,
            &job_repo::NewJob {
                id: crate::JobId::new(),
                kind: SCAN_JOB_KIND.to_owned(),
                subject: Some(lib_id.to_string()),
                config: serde_json::json!({
                    "library_id": lib_id.to_string(),
                    "generation": 0,
                    "origin": SCAN_ORIGIN,
                    "snapshot_at": now,
                    "total": items.len(),
                })
                .to_string(),
                priority: 100,
                available_at: now,
                max_attempts: 0,
                max_interruptions: 2,
                dedupe_key: None,
                owner_user_id: None,
                created_at: now,
            },
        )
        .await
        .expect("insert scan job");
        job_repo::claim_next(&pool, &db.handle, &[SCAN_JOB_KIND], now)
            .await
            .expect("claim")
            .expect("claimed");

        let recovery = queue.start().await.expect("queue starts");
        assert_eq!(recovery.requeued, 1);
        let stored = wait_library_probe_status(&pool, &lib_id, PipelineStatus::Done).await;
        assert_eq!(stored.probe_done, 4, "only pending rows were probed");
        assert_eq!(stored.probe_total, 4);
        assert_eq!(svc.scan_candidate_count(&lib_id).await.expect("count"), 0);

        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        loop {
            let row = queue.get(&job.id).await.expect("job row");
            if row.status == crate::JobStatus::Succeeded {
                assert_eq!(row.interruptions, 1);
                break;
            }
            assert!(
                tokio::time::Instant::now() <= deadline,
                "recovered bulk probe never reached Succeeded: {:?}",
                row.status
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    #[tokio::test]
    async fn recovered_bulk_scan_with_no_pending_rows_closes_running_status() {
        use mariner_db::models::job as job_repo;

        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let (lib_id, items) = seed_library_items(&pool, &handle, "recover-clean", 2).await;
        let svc = ProbeService::new_for_test(pool.clone(), 2, handle.clone())
            .await
            .with_runner(Arc::new(OkProbeRunner {
                calls: AtomicUsize::new(0),
            }));
        let inputs: Vec<ProbeInput> = items
            .iter()
            .map(|item| ProbeInput {
                library_id: lib_id.clone(),
                item_id: item.id.clone(),
                path: item.path.clone(),
                mtime: item.mtime,
                size: item.size,
            })
            .collect();
        assert_eq!(svc.probe_batch(&inputs).await.probed, 2);
        let report = svc.probe_batch(&inputs).await;
        assert_eq!(report.already_fresh, 2);

        let queue = crate::services::QueueService::new(
            pool.clone(),
            crate::services::ExecutorRegistry::from_jobs(vec![
                crate::services::ops::jobs::scheduler::probe_scan_job(svc.clone()),
            ]),
        )
        .with_write_actor(db.handle.clone())
        .with_config(crate::services::QueueConfig {
            max_concurrent: 8,
            retry_base_seconds: 0,
        });
        let _svc = svc.with_queue(queue.clone());

        handle
            .update(
                mariner_db::write_actor::WritePriority::Low,
                mariner_db::write_actor::TableName::Libraries,
                vec!["probe_status", "probe_done", "probe_total", "probe_failed"],
                vec![
                    mariner_db::write_actor::SqlValue::text("running"),
                    mariner_db::write_actor::SqlValue::integer(0),
                    mariner_db::write_actor::SqlValue::integer(2),
                    mariner_db::write_actor::SqlValue::integer(0),
                ],
                vec!["id"],
                vec![mariner_db::write_actor::SqlValue::text(lib_id.as_str())],
            )
            .await
            .expect("stamp stuck running");

        let now = test_support::now_secs();
        let job = job_repo::insert(
            &db.handle,
            &job_repo::NewJob {
                id: crate::JobId::new(),
                kind: SCAN_JOB_KIND.to_owned(),
                subject: Some(lib_id.to_string()),
                config: serde_json::json!({
                    "library_id": lib_id.to_string(),
                    "generation": 0,
                    "origin": SCAN_ORIGIN,
                    "snapshot_at": now,
                    "total": 2,
                })
                .to_string(),
                priority: 100,
                available_at: now,
                max_attempts: 0,
                max_interruptions: 2,
                dedupe_key: None,
                owner_user_id: None,
                created_at: now,
            },
        )
        .await
        .expect("insert scan job");
        job_repo::claim_next(&pool, &db.handle, &[SCAN_JOB_KIND], now)
            .await
            .expect("claim")
            .expect("claimed");
        let recovery = queue.start().await.expect("queue starts");
        assert_eq!(recovery.requeued, 1);

        let stored = wait_library_probe_status(&pool, &lib_id, PipelineStatus::Done).await;
        assert_eq!(stored.probe_done, 2);
        assert_eq!(stored.probe_total, 2);
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let row = queue.get(&job.id).await.expect("job row");
            if row.status == crate::JobStatus::Succeeded {
                break;
            }
            assert!(
                tokio::time::Instant::now() <= deadline,
                "recovered empty scan job never succeeded: {:?}",
                row.status
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    #[tokio::test]
    async fn scan_jobs_share_probe_concurrency_limit_across_libraries() {
        struct CountingRunner {
            active: Arc<AtomicUsize>,
            max_active: Arc<AtomicUsize>,
        }
        #[async_trait::async_trait]
        impl ProbeRunner for CountingRunner {
            async fn probe(&self, _path: &Path) -> Result<ProbedTechnicalInfo, ProbeError> {
                let current = self.active.fetch_add(1, Ordering::SeqCst) + 1;
                self.max_active.fetch_max(current, Ordering::SeqCst);
                tokio::time::sleep(Duration::from_millis(15)).await;
                self.active.fetch_sub(1, Ordering::SeqCst);
                Ok(ProbedTechnicalInfo::default())
            }
        }

        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let (lib_a, items_a) = seed_library_items(&pool, &handle, "conc-a", 6).await;
        let (lib_b, items_b) = seed_library_items(&pool, &handle, "conc-b", 6).await;
        let active = Arc::new(AtomicUsize::new(0));
        let max_active = Arc::new(AtomicUsize::new(0));
        let svc = ProbeService::new_for_test(pool.clone(), 2, handle.clone())
            .await
            .with_runner(Arc::new(CountingRunner {
                active: active.clone(),
                max_active: max_active.clone(),
            }));
        let (svc, _queue) = with_queue(&db, svc).await;

        let (accepted_a, accepted_b) = tokio::join!(
            start_bulk_run(&svc, &handle, &lib_a, items_a.len()),
            start_bulk_run(&svc, &handle, &lib_b, items_b.len()),
        );
        assert_eq!(accepted_a, 1);
        assert_eq!(accepted_b, 1);
        let stored_a = wait_library_probe_status(&pool, &lib_a, PipelineStatus::Done).await;
        let stored_b = wait_library_probe_status(&pool, &lib_b, PipelineStatus::Done).await;
        assert_eq!(stored_a.probe_done, 6);
        assert_eq!(stored_b.probe_done, 6);
        let max = max_active.load(Ordering::SeqCst);
        assert!(max <= 2, "shared probe limit exceeded: {max}");
        assert!(
            max >= 2,
            "concurrent scans should use available permits: {max}"
        );
    }

    #[tokio::test]
    async fn bulk_scan_enqueue_full_leaves_candidates_pending_without_stuck_status() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let (lib_id, items) = seed_library_items(&pool, &handle, "full-movies", 3).await;
        let svc = ProbeService::new_for_test(pool.clone(), 1, handle.clone())
            .await
            .with_runner(Arc::new(OkProbeRunner {
                calls: AtomicUsize::new(0),
            }));
        let registry = crate::services::ExecutorRegistry::from_jobs(vec![
            crate::services::ops::jobs::scheduler::probe_scan_job(svc.clone()),
        ]);
        let queue = crate::services::QueueService::new(pool.clone(), registry)
            .with_write_actor(db.handle.clone());
        let svc = svc.with_queue(queue);

        use mariner_db::models::job as job_repo;

        let now = test_support::now_secs();
        let stubs: Vec<job_repo::NewJob> = (0..1_000)
            .map(|_| job_repo::NewJob {
                id: crate::JobId::new(),
                kind: "stub".to_owned(),
                subject: None,
                config: "{}".to_owned(),
                priority: 0,
                available_at: now,
                max_attempts: 0,
                max_interruptions: 0,
                dedupe_key: None,
                owner_user_id: None,
                created_at: now,
            })
            .collect();
        let inserted = futures_util::future::join_all(
            stubs.iter().map(|new| job_repo::insert(&db.handle, new)),
        )
        .await;
        for result in inserted {
            result.expect("fill queue");
        }

        let accepted = start_bulk_run(&svc, &handle, &lib_id, items.len()).await;
        assert_eq!(accepted, 0, "queue cap rejects the single bulk job");
        let stored = library::find_by_id(&pool, lib_id.clone())
            .await
            .expect("find library");
        assert_eq!(stored.probe_status, PipelineStatus::Cancelled);
        assert_eq!(stored.probe_done, 0);
        assert_eq!(stored.probe_total, 3, "stamped total preserved");
        assert_eq!(
            svc.scan_candidate_count(&lib_id).await.expect("count"),
            3,
            "all candidates remain durably pending"
        );
    }

    #[tokio::test]
    async fn bulk_scan_uses_pinned_snapshot_for_backoff_candidates() {
        use mariner_db::models::probe_state::record_probe_failure;

        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let (lib_id, items) = seed_library_items(&pool, &handle, "snapshot-movies", 2).await;
        let failed = items[1].clone();
        record_probe_failure(
            &pool,
            &handle,
            failed.id.clone(),
            failed.mtime,
            failed.size,
            mariner_types::PROBE_VERSION,
            "corrupt",
        )
        .await
        .expect("record failure");

        // At the current instant the failed item is still in backoff. A
        // snapshot two hours later makes it due; the job must use that pinned
        // snapshot for every page rather than re-reading the clock.
        let now = test_support::now_secs();
        let future_snapshot = now + 7_200;
        let counting = ProbeService::new_for_test(pool.clone(), 1, handle.clone()).await;
        assert_eq!(
            counting
                .scan_candidate_count_at(&lib_id, now)
                .await
                .expect("count now"),
            1,
            "failed item excluded at current time"
        );
        assert_eq!(
            counting
                .scan_candidate_count_at(&lib_id, future_snapshot)
                .await
                .expect("count future"),
            2,
            "failed item included at future snapshot"
        );

        let svc = ProbeService::new_for_test(pool.clone(), 2, handle.clone())
            .await
            .with_runner(Arc::new(OkProbeRunner {
                calls: AtomicUsize::new(0),
            }));
        let queue = crate::services::QueueService::new(
            pool.clone(),
            crate::services::ExecutorRegistry::from_jobs(vec![
                crate::services::ops::jobs::scheduler::probe_scan_job(svc.clone()),
            ]),
        )
        .with_write_actor(db.handle.clone())
        .with_config(crate::services::QueueConfig {
            max_concurrent: 8,
            retry_base_seconds: 0,
        });
        let svc = svc.with_queue(queue.clone());
        let now = test_support::now_secs();
        let future_snapshot = now + 7_200;
        svc.note_run_started(&lib_id);
        handle
            .update(
                mariner_db::write_actor::WritePriority::Low,
                mariner_db::write_actor::TableName::Libraries,
                vec!["probe_status", "probe_done", "probe_total", "probe_failed"],
                vec![
                    mariner_db::write_actor::SqlValue::text("running"),
                    mariner_db::write_actor::SqlValue::integer(0),
                    mariner_db::write_actor::SqlValue::integer(2),
                    mariner_db::write_actor::SqlValue::integer(0),
                ],
                vec!["id"],
                vec![mariner_db::write_actor::SqlValue::text(lib_id.as_str())],
            )
            .await
            .expect("stamp running");
        assert_eq!(svc.enqueue_scan_run(&lib_id, 2, future_snapshot).await, 1);
        svc.seal_run(&lib_id).await;
        queue.start().await.expect("queue starts");
        let stored = wait_library_probe_status(&pool, &lib_id, PipelineStatus::Done).await;
        assert_eq!(stored.probe_done, 2);
        assert_eq!(stored.probe_total, 2);
        assert_eq!(
            counting
                .scan_candidate_count_at(&lib_id, future_snapshot)
                .await
                .expect("count future after run"),
            0,
            "both snapshot candidates probed"
        );
    }

    #[tokio::test]
    async fn bulk_scan_reconciles_candidates_resolved_externally() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let (lib_id, items) = seed_library_items(&pool, &handle, "external-movies", 2).await;
        let svc = ProbeService::new_for_test(pool.clone(), 2, handle.clone())
            .await
            .with_runner(Arc::new(OkProbeRunner {
                calls: AtomicUsize::new(0),
            }));
        let queue = crate::services::QueueService::new(
            pool.clone(),
            crate::services::ExecutorRegistry::from_jobs(vec![
                crate::services::ops::jobs::scheduler::probe_job(svc.clone()),
                crate::services::ops::jobs::scheduler::probe_scan_job(svc.clone()),
            ]),
        )
        .with_write_actor(db.handle.clone())
        .with_config(crate::services::QueueConfig {
            max_concurrent: 8,
            retry_base_seconds: 0,
        });
        let svc = svc.with_queue(queue.clone());
        svc.note_run_started(&lib_id);
        handle
            .update(
                mariner_db::write_actor::WritePriority::Low,
                mariner_db::write_actor::TableName::Libraries,
                vec!["probe_status", "probe_done", "probe_total", "probe_failed"],
                vec![
                    mariner_db::write_actor::SqlValue::text("running"),
                    mariner_db::write_actor::SqlValue::integer(0),
                    mariner_db::write_actor::SqlValue::integer(2),
                    mariner_db::write_actor::SqlValue::integer(0),
                ],
                vec!["id"],
                vec![mariner_db::write_actor::SqlValue::text(lib_id.as_str())],
            )
            .await
            .expect("stamp running");
        let snapshot_at = test_support::now_secs();
        assert_eq!(svc.enqueue_scan_run(&lib_id, 2, snapshot_at).await, 1);
        svc.seal_run(&lib_id).await;

        // Resolve one candidate through an on-demand batch before the queued
        // scan job runs; the snapshot still contained both candidates.
        let first = items[0].clone();
        let report = svc
            .probe_batch(&[ProbeInput {
                library_id: lib_id.clone(),
                item_id: first.id.clone(),
                path: first.path.clone(),
                mtime: first.mtime,
                size: first.size,
            }])
            .await;
        assert_eq!(report.probed, 1);

        queue.start().await.expect("queue starts");
        let stored = wait_library_probe_status(&pool, &lib_id, PipelineStatus::Done).await;
        assert_eq!(stored.probe_done, 2, "all snapshot candidates settled");
        assert_eq!(stored.probe_total, 2);
    }

    #[tokio::test]
    async fn malformed_probe_scan_config_releases_the_pending_reservation() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let (lib_id, items) = seed_library_items(&pool, &handle, "malformed-movies", 1).await;
        let calls = Arc::new(AtomicUsize::new(0));
        let svc = ProbeService::new_for_test(pool.clone(), 1, handle.clone())
            .await
            .with_runner(Arc::new(OkProbeRunner {
                calls: AtomicUsize::new(0),
            }));
        let queue = crate::services::QueueService::new(
            pool.clone(),
            crate::services::ExecutorRegistry::from_jobs(vec![
                crate::services::ops::jobs::scheduler::probe_scan_job(svc.clone()),
            ]),
        )
        .with_write_actor(db.handle.clone())
        .with_config(crate::services::QueueConfig {
            max_concurrent: 8,
            retry_base_seconds: 0,
        });
        let svc = svc.with_queue(queue.clone());
        svc.note_run_started(&lib_id);
        handle
            .update(
                mariner_db::write_actor::WritePriority::Low,
                mariner_db::write_actor::TableName::Libraries,
                vec!["probe_status", "probe_done", "probe_total", "probe_failed"],
                vec![
                    mariner_db::write_actor::SqlValue::text("running"),
                    mariner_db::write_actor::SqlValue::integer(0),
                    mariner_db::write_actor::SqlValue::integer(1),
                    mariner_db::write_actor::SqlValue::integer(0),
                ],
                vec!["id"],
                vec![mariner_db::write_actor::SqlValue::text(lib_id.as_str())],
            )
            .await
            .expect("stamp running");
        assert_eq!(
            svc.enqueue_scan_run(&lib_id, 1, test_support::now_secs())
                .await,
            1
        );
        svc.seal_run(&lib_id).await;
        handle
            .update(
                mariner_db::write_actor::WritePriority::Low,
                mariner_db::write_actor::TableName::Jobs,
                vec!["config"],
                vec![mariner_db::write_actor::SqlValue::text("{}")],
                vec!["kind"],
                vec![mariner_db::write_actor::SqlValue::text(SCAN_JOB_KIND)],
            )
            .await
            .expect("corrupt config");

        queue.start().await.expect("queue starts");
        let stored = wait_library_probe_status(&pool, &lib_id, PipelineStatus::Cancelled).await;
        assert_eq!(stored.probe_done, 0);
        assert_eq!(stored.probe_total, 1);
        assert!(!svc.active(&lib_id));
        assert_eq!(
            calls.load(Ordering::SeqCst),
            0,
            "malformed job must not probe"
        );
        let _ = items;
    }

    #[tokio::test]
    async fn bulk_scan_finalizes_when_handler_finishes_before_seal() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let (lib_id, items) = seed_library_items(&pool, &handle, "seal-after", 1).await;
        let svc = ProbeService::new_for_test(pool.clone(), 1, handle.clone())
            .await
            .with_runner(Arc::new(OkProbeRunner {
                calls: AtomicUsize::new(0),
            }));
        let (svc, queue) = with_queue(&db, svc).await;
        svc.note_run_started(&lib_id);
        handle
            .update(
                mariner_db::write_actor::WritePriority::Low,
                mariner_db::write_actor::TableName::Libraries,
                vec!["probe_status", "probe_done", "probe_total", "probe_failed"],
                vec![
                    mariner_db::write_actor::SqlValue::text("running"),
                    mariner_db::write_actor::SqlValue::integer(0),
                    mariner_db::write_actor::SqlValue::integer(1),
                    mariner_db::write_actor::SqlValue::integer(0),
                ],
                vec!["id"],
                vec![mariner_db::write_actor::SqlValue::text(lib_id.as_str())],
            )
            .await
            .expect("stamp running");
        assert_eq!(
            svc.enqueue_scan_run(&lib_id, 1, test_support::now_secs())
                .await,
            1
        );
        let decimal = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let (jobs, _) = queue
                .list(mariner_db::models::job::JobFilter {
                    kind: Some(SCAN_JOB_KIND.to_owned()),
                    ..mariner_db::models::job::JobFilter::default()
                })
                .await
                .expect("list jobs");
            if jobs
                .iter()
                .any(|job| job.status == crate::JobStatus::Succeeded)
            {
                break;
            }
            assert!(
                tokio::time::Instant::now() <= decimal,
                "handler never finished before seal"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let stored = library::find_by_id(&pool, lib_id.clone())
            .await
            .expect("find library");
        assert_eq!(stored.probe_status, PipelineStatus::Running);
        assert!(svc.active(&lib_id));

        svc.seal_run(&lib_id).await;
        let stored = wait_library_probe_status(&pool, &lib_id, PipelineStatus::Done).await;
        assert_eq!(stored.probe_done, 1);
        assert_eq!(stored.probe_total, 1);
        let _ = items;
    }

    #[tokio::test]
    async fn bulk_scan_progress_event_reports_full_total() {
        use crate::events::{EventSubscriber, ProbeBatchProgress};

        #[derive(Clone)]
        struct Capture {
            last: Arc<Mutex<Option<ProbeBatchProgress>>>,
        }
        #[async_trait::async_trait]
        impl EventSubscriber for Capture {
            fn interested_in(&self, event: &dyn crate::events::DomainEvent) -> bool {
                event.event_name() == ProbeBatchProgress::EVENT_NAME
            }
            async fn handle(&self, event: &dyn crate::events::DomainEvent) {
                let progress = event
                    .as_any()
                    .downcast_ref::<ProbeBatchProgress>()
                    .expect("downcast");
                *self.last.lock().unwrap_or_else(|e| e.into_inner()) = Some(progress.clone());
            }
        }

        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let (lib_id, items) = seed_library_items(&pool, &handle, "progress-movies", 3).await;
        let mut bus = EventBus::new();
        let capture = Capture {
            last: Arc::new(Mutex::new(None)),
        };
        bus.subscribe(capture.clone());
        let svc = ProbeService::new_for_test(pool.clone(), 2, handle.clone())
            .await
            .with_runner(Arc::new(OkProbeRunner {
                calls: AtomicUsize::new(0),
            }))
            .with_events(bus);
        let (svc, _queue) = with_queue(&db, svc).await;
        assert_eq!(start_bulk_run(&svc, &handle, &lib_id, items.len()).await, 1);
        wait_library_probe_status(&pool, &lib_id, PipelineStatus::Done).await;
        let last = capture
            .last
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let progress = last.expect("bulk probe progress event");
        assert_eq!(progress.done, 3);
        assert_eq!(progress.total, 3);
        assert_eq!(progress.probed, 3);
        assert_eq!(progress.failed, 0);
    }

    #[tokio::test]
    async fn on_demand_probe_does_not_mutate_active_scan_counters() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let (lib_id, items) = seed_library_items(&pool, &handle, "ondemand-counters", 1).await;
        let svc = ProbeService::new_for_test(pool.clone(), 1, handle.clone())
            .await
            .with_runner(Arc::new(OkProbeRunner {
                calls: AtomicUsize::new(0),
            }));
        let (svc, queue) = with_queue(&db, svc).await;
        svc.note_run_started(&lib_id);
        let c = probe_counters_for(&svc.counters, &lib_id);
        let item = items[0].clone();
        assert_eq!(
            svc.enqueue_probes(vec![ProbeInput {
                library_id: lib_id.clone(),
                item_id: item.id.clone(),
                path: item.path.clone(),
                mtime: item.mtime,
                size: item.size,
            }])
            .await,
            1
        );
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let (rows, _) = queue
                .list(mariner_db::models::job::JobFilter {
                    kind: Some(JOB_KIND.to_owned()),
                    ..mariner_db::models::job::JobFilter::default()
                })
                .await
                .expect("list jobs");
            if rows
                .iter()
                .any(|job| job.status == crate::JobStatus::Succeeded)
            {
                break;
            }
            assert!(
                tokio::time::Instant::now() <= deadline,
                "on-demand job never succeeded"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(c.enqueued_total.load(Ordering::SeqCst), 0);
        assert_eq!(c.pending_jobs.load(Ordering::SeqCst), 0);
        assert_eq!(c.total_processed.load(Ordering::SeqCst), 0);
        svc.cancel_run(&lib_id).await;
    }

    #[tokio::test]
    async fn cancel_run_finds_recovered_job_before_counters_are_adopted() {
        use mariner_db::models::job as job_repo;

        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let (lib_id, items) = seed_library_items(&pool, &handle, "recovered-cancel", 2).await;
        let svc = ProbeService::new_for_test(pool.clone(), 1, handle.clone())
            .await
            .with_runner(Arc::new(OkProbeRunner {
                calls: AtomicUsize::new(0),
            }));
        let queue = crate::services::QueueService::new(
            pool.clone(),
            crate::services::ExecutorRegistry::from_jobs(vec![
                crate::services::ops::jobs::scheduler::probe_scan_job(svc.clone()),
            ]),
        )
        .with_write_actor(db.handle.clone())
        .with_config(crate::services::QueueConfig {
            max_concurrent: 8,
            retry_base_seconds: 0,
        });
        let svc = svc.with_queue(queue.clone());

        let now = test_support::now_secs();
        let job = job_repo::insert(
            &db.handle,
            &job_repo::NewJob {
                id: crate::JobId::new(),
                kind: SCAN_JOB_KIND.to_owned(),
                subject: Some(lib_id.to_string()),
                config: serde_json::json!({
                    "library_id": lib_id.to_string(),
                    "generation": 0,
                    "origin": SCAN_ORIGIN,
                    "snapshot_at": now,
                    "total": items.len(),
                })
                .to_string(),
                priority: 100,
                available_at: now,
                max_attempts: 0,
                max_interruptions: 2,
                dedupe_key: None,
                owner_user_id: None,
                created_at: now,
            },
        )
        .await
        .expect("insert scan job");
        job_repo::claim_next(&pool, &db.handle, &[SCAN_JOB_KIND], now)
            .await
            .expect("claim")
            .expect("claimed");
        handle
            .update(
                mariner_db::write_actor::WritePriority::Low,
                mariner_db::write_actor::TableName::Libraries,
                vec!["probe_status", "probe_done", "probe_total", "probe_failed"],
                vec![
                    mariner_db::write_actor::SqlValue::text("running"),
                    mariner_db::write_actor::SqlValue::integer(0),
                    mariner_db::write_actor::SqlValue::integer(2),
                    mariner_db::write_actor::SqlValue::integer(0),
                ],
                vec!["id"],
                vec![mariner_db::write_actor::SqlValue::text(lib_id.as_str())],
            )
            .await
            .expect("stamp running");

        // Local counters are inactive after a restart; cancel_run must still
        // find and cancel the recovered job without adopting its counters.
        assert!(!svc.active(&lib_id));
        svc.cancel_run(&lib_id).await;
        let stored = wait_library_probe_status(&pool, &lib_id, PipelineStatus::Cancelled).await;
        assert_eq!(stored.probe_done, 0);
        assert_eq!(stored.probe_total, 2);
        queue.start().await.expect("queue starts");
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let row = queue.get(&job.id).await.expect("job row");
            if row.status == crate::JobStatus::Cancelled {
                break;
            }
            assert!(
                tokio::time::Instant::now() <= deadline,
                "recovered job was not cancelled: {:?}",
                row.status
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    #[tokio::test]
    async fn recovered_probe_scan_does_not_clobber_a_newer_run() {
        use mariner_db::models::job as job_repo;

        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let (lib_id, items) = seed_library_items(&pool, &handle, "race-movies", 2).await;
        let svc = ProbeService::new_for_test(pool.clone(), 1, handle.clone())
            .await
            .with_runner(Arc::new(OkProbeRunner {
                calls: AtomicUsize::new(0),
            }));
        let queue = crate::services::QueueService::new(
            pool.clone(),
            crate::services::ExecutorRegistry::from_jobs(vec![
                crate::services::ops::jobs::scheduler::probe_scan_job(svc.clone()),
            ]),
        )
        .with_write_actor(db.handle.clone())
        .with_config(crate::services::QueueConfig {
            max_concurrent: 8,
            retry_base_seconds: 0,
        });
        let svc = svc.with_queue(queue.clone());

        let now = test_support::now_secs();
        let job = job_repo::insert(
            &db.handle,
            &job_repo::NewJob {
                id: crate::JobId::new(),
                kind: SCAN_JOB_KIND.to_owned(),
                subject: Some(lib_id.to_string()),
                config: serde_json::json!({
                    "library_id": lib_id.to_string(),
                    "generation": 0,
                    "origin": SCAN_ORIGIN,
                    "snapshot_at": now,
                    "total": 2,
                })
                .to_string(),
                priority: 100,
                available_at: now,
                max_attempts: 0,
                max_interruptions: 2,
                dedupe_key: None,
                owner_user_id: None,
                created_at: now,
            },
        )
        .await
        .expect("insert old scan job");
        job_repo::claim_next(&pool, &db.handle, &[SCAN_JOB_KIND], now)
            .await
            .expect("claim")
            .expect("claimed");

        // A newer scan starts before the recovered job is dispatched.
        svc.note_run_started(&lib_id);
        handle
            .update(
                mariner_db::write_actor::WritePriority::Low,
                mariner_db::write_actor::TableName::Libraries,
                vec!["probe_status", "probe_done", "probe_total", "probe_failed"],
                vec![
                    mariner_db::write_actor::SqlValue::text("running"),
                    mariner_db::write_actor::SqlValue::integer(0),
                    mariner_db::write_actor::SqlValue::integer(1),
                    mariner_db::write_actor::SqlValue::integer(0),
                ],
                vec!["id"],
                vec![mariner_db::write_actor::SqlValue::text(lib_id.as_str())],
            )
            .await
            .expect("stamp newer run");
        let c = probe_counters_for(&svc.counters, &lib_id);
        let new_generation = c.generation.load(Ordering::Relaxed);

        queue.start().await.expect("queue starts");
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let row = queue.get(&job.id).await.expect("job row");
            if row.status == crate::JobStatus::Succeeded {
                break;
            }
            assert!(
                tokio::time::Instant::now() <= deadline,
                "old scan job never settled: {:?}",
                row.status
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(c.generation.load(Ordering::Relaxed), new_generation);
        assert!(c.run_active.load(Ordering::SeqCst));
        assert_eq!(c.enqueued_total.load(Ordering::SeqCst), 0);
        assert_eq!(c.pending_jobs.load(Ordering::SeqCst), 0);
        let stored = library::find_by_id(&pool, lib_id.clone())
            .await
            .expect("find library");
        assert_eq!(stored.probe_status, PipelineStatus::Running);
        assert_eq!(stored.probe_total, 1, "newer run total untouched");
        assert!(svc.scan_candidate_count(&lib_id).await.expect("count") > 0);
        let _ = items;
    }

    #[tokio::test]
    async fn sql_probe_candidate_filter_matches_rust_retry_budget() {
        use mariner_db::models::probe_state::record_probe_failure;

        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let (lib_id, items) = seed_library_items(&pool, &handle, "parity-movies", 5).await;
        // Item 0: fresh (excluded by freshness); item 1: never probed;
        // item 2: failed once; item 3: failed three times (terminal);
        // item 4: failed then replaced (re-armed).
        let fresh = items[0].clone();
        let probe_svc = ProbeService::new_for_test(pool.clone(), 1, handle.clone())
            .await
            .with_runner(Arc::new(OkProbeRunner {
                calls: AtomicUsize::new(0),
            }));
        let report = probe_svc
            .probe_batch(&[ProbeInput {
                library_id: lib_id.clone(),
                item_id: fresh.id.clone(),
                path: fresh.path.clone(),
                mtime: fresh.mtime,
                size: fresh.size,
            }])
            .await;
        assert_eq!(report.probed, 1);
        for _ in 0..1 {
            record_probe_failure(
                &pool,
                &handle,
                items[2].id.clone(),
                items[2].mtime,
                items[2].size,
                mariner_types::PROBE_VERSION,
                "corrupt",
            )
            .await
            .expect("failure");
        }
        for _ in 0..3 {
            record_probe_failure(
                &pool,
                &handle,
                items[3].id.clone(),
                items[3].mtime,
                items[3].size,
                mariner_types::PROBE_VERSION,
                "corrupt",
            )
            .await
            .expect("terminal");
        }
        record_probe_failure(
            &pool,
            &handle,
            items[4].id.clone(),
            items[4].mtime,
            items[4].size,
            mariner_types::PROBE_VERSION,
            "corrupt",
        )
        .await
        .expect("failure");
        media_item::update_size_mtime(
            &pool,
            &handle,
            &media_item::UpdateSizeMtime {
                id: items[4].id.clone(),
                size: items[4].size + 1,
                mtime: items[4].mtime + 1,
            },
        )
        .await
        .expect("replace file");

        let candidates = media_item::find_probe_needing_by_library_id(&pool, lib_id.clone())
            .await
            .expect("all candidates");
        let ids: Vec<ItemId> = candidates.iter().map(|item| item.id.clone()).collect();
        let states = models::probe_state::find_for_items_batch(&pool, &ids)
            .await
            .expect("states");
        let now = test_support::now_secs();
        for snapshot_at in [now, now + 3_600, now + 7_200, now + 90_000] {
            let mut expected: Vec<ItemId> = candidates
                .iter()
                .filter(|item| {
                    crate::services::background_retry_due(
                        states.get(&item.id),
                        item.mtime,
                        item.size,
                        snapshot_at,
                    )
                })
                .map(|item| item.id.clone())
                .collect();
            expected.sort_by_key(|id| id.to_string());

            let filter = models::media_item::ProbeCandidateFilter {
                library_id: lib_id.clone(),
                probe_version: mariner_types::PROBE_VERSION,
                now: snapshot_at,
                max_attempts: crate::services::probe_state::PROBE_MAX_ATTEMPTS,
                backoff_base_seconds: crate::services::probe_state::PROBE_BACKOFF_BASE_SECONDS,
                backoff_cap_seconds: crate::services::probe_state::PROBE_BACKOFF_CAP_SECONDS,
            };
            let mut actual = Vec::new();
            let mut after: Option<(String, String)> = None;
            loop {
                let page = models::media_item::find_probe_needing_page_by_library_id(
                    &pool,
                    &filter,
                    after
                        .as_ref()
                        .map(|(path, id)| (path.as_str(), id.as_str())),
                    2,
                )
                .await
                .expect("page");
                if page.is_empty() {
                    break;
                }
                for item in &page {
                    actual.push(item.id.clone());
                }
                let last = page.last().expect("non-empty");
                after = Some((last.path.clone(), last.id.to_string()));
            }
            actual.sort_by_key(|id| id.to_string());
            assert_eq!(actual, expected, "page mismatch at {snapshot_at}");
            let count = models::media_item::count_probe_needing_by_library_id(&pool, &filter)
                .await
                .expect("count");
            assert_eq!(
                count as usize,
                expected.len(),
                "count mismatch at {snapshot_at}"
            );
        }
    }
}
