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
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{OwnedSemaphorePermit, Semaphore, oneshot};

mod lifecycle;
mod scan;

pub use lifecycle::ProbeRunGuard;
use lifecycle::{
    ProbeCounters, RunPhase, TrackedJobGuard, probe_counters_for, probe_maybe_finalize,
};

/// Queue kind for one item probe job (on-demand single-item requests).
pub const JOB_KIND: &str = "probe";

/// Queue kind for one scan's bulk probe run. One row per scan keeps a large
/// library from competing for the queue's 1,000-active-job ceiling, following
/// the `enrich` bulk-job precedent.
pub const SCAN_JOB_KIND: &str = "probe_scan";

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

/// Queue payload shared by producer and consumer.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct ProbeJobConfig {
    library_id: String,
    generation: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    origin: Option<String>,
    /// True only for jobs that reserved counters on a tracked scan run.
    /// Untracked on-demand jobs still probe, but never touch run accounting.
    #[serde(default)]
    tracked: bool,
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
    pub(super) async fn probe_input(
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

    /// Begin a tracked scan-probe run: resets the counters, marks it feeding,
    /// and returns a guard whose explicit [`seal`](ProbeRunGuard::seal) closes
    /// the run (or whose drop seals asynchronously if the caller unwinds).
    /// **Owns the reset** — callers must not also call
    /// [`reset_counters`](Self::reset_counters).
    pub fn note_run_started(&self, library_id: &LibraryId) -> ProbeRunGuard {
        let c = probe_counters_for(&self.counters, library_id);
        c.reset_for_run();
        ProbeRunGuard::new(self.clone(), library_id.clone())
    }

    /// Close the enqueue phase of a tracked run and finalize it if no accepted
    /// work remains. Prefer sealing through the [`ProbeRunGuard`] returned by
    /// [`note_run_started`](Self::note_run_started); this remains the shared
    /// seal entry point for the guard and future feeding strategies.
    pub async fn seal_run(&self, library_id: &LibraryId) {
        let c = probe_counters_for(&self.counters, library_id);
        {
            let mut phase = c.phase.lock().unwrap_or_else(|e| e.into_inner());
            if *phase == RunPhase::Feeding {
                *phase = RunPhase::Sealed;
            }
        }
        probe_maybe_finalize(
            &self.counters,
            library_id,
            &self.write_actor,
            self.events.as_ref(),
        )
        .await;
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
            .is_some_and(|c| c.is_active())
    }

    pub fn reset_counters(&self, library_id: &LibraryId) {
        probe_counters_for(&self.counters, library_id).reset();
    }

    /// Enqueue one job per item, returning how many were created (an item already
    /// queued coalesces on its dedupe key). A full queue stops the batch; the
    /// remainder is covered by on-demand requests or a later scan.
    pub async fn enqueue_probes(&self, items: Vec<ProbeInput>) -> usize {
        self.enqueue_probes_inner(items, None).await
    }

    /// Enqueue scan-fed probe jobs, tagged so cancelling the scan run can cancel
    /// only this scan's queued work.
    pub async fn enqueue_scan_probes(&self, items: Vec<ProbeInput>) -> usize {
        self.enqueue_probes_inner(items, Some(SCAN_ORIGIN)).await
    }

    async fn enqueue_probes_inner(&self, items: Vec<ProbeInput>, origin: Option<&str>) -> usize {
        let Some(queue) = self.queue.get() else {
            return 0;
        };
        let mut accepted = 0usize;
        for input in items {
            let c = probe_counters_for(&self.counters, &input.library_id);
            if c.cancel_requested.load(Ordering::Acquire) {
                break;
            }
            let generation = c.generation.load(Ordering::Acquire);
            // Reserve run accounting before awaiting the queue so a fast job
            // cannot finish before its pending count exists, and an enqueue in
            // flight keeps finalization waiting through `pending_jobs`.
            let tracked = {
                let phase = c.phase.lock().unwrap_or_else(|e| e.into_inner());
                if *phase == RunPhase::Feeding {
                    c.enqueued_total.fetch_add(1, Ordering::Release);
                    c.pending_jobs.fetch_add(1, Ordering::Release);
                    true
                } else {
                    false
                }
            };
            let config = serde_json::to_value(ProbeJobConfig {
                library_id: input.library_id.to_string(),
                generation,
                origin: origin.map(str::to_owned),
                tracked,
            })
            .unwrap_or(serde_json::Value::Null);
            let request = EnqueueRequest::new(JOB_KIND)
                .subject(Some(input.item_id.to_string()))
                .config(config)
                .dedupe_key(Some(format!("{JOB_KIND}:{}", input.item_id)));
            let created = match queue.enqueue(request).await {
                Ok(outcome) => outcome.is_created(),
                Err(QueueError::Full) => {
                    self.rollback_tracked_enqueue(&c, &input.library_id, tracked)
                        .await;
                    break;
                }
                Err(error) => {
                    self.rollback_tracked_enqueue(&c, &input.library_id, tracked)
                        .await;
                    tracing::warn!(item_id = %input.item_id, error = %error, "probe enqueue failed");
                    continue;
                }
            };
            if created {
                accepted += 1;
            } else {
                self.rollback_tracked_enqueue(&c, &input.library_id, tracked)
                    .await;
            }
        }
        accepted
    }

    async fn rollback_tracked_enqueue(
        &self,
        c: &Arc<ProbeCounters>,
        library_id: &LibraryId,
        tracked: bool,
    ) {
        if !tracked {
            return;
        }
        {
            let phase = c.phase.lock().unwrap_or_else(|e| e.into_inner());
            if *phase != RunPhase::Idle {
                c.enqueued_total.fetch_sub(1, Ordering::Release);
                let _ = c
                    .pending_jobs
                    .try_update(Ordering::Release, Ordering::Relaxed, |v| {
                        Some(v.saturating_sub(1))
                    });
            }
        }
        probe_maybe_finalize(
            &self.counters,
            library_id,
            &self.write_actor,
            self.events.as_ref(),
        )
        .await;
    }

    /// Cancel the active scan probe run: transition this scan's queued jobs to
    /// `cancelled`, signal a running bulk job to stop promptly, and finalize as
    /// `cancelled` once the run is sealed and nothing remains pending. Remaining
    /// candidates stay durably pending.
    pub async fn cancel_run(&self, library_id: &LibraryId) {
        let c = probe_counters_for(&self.counters, library_id);
        c.cancel_requested.store(true, Ordering::Release);
        let active = c.is_active();
        let generation = if active {
            Some(c.generation.load(Ordering::Acquire))
        } else {
            None
        };
        let mut cancelled_any = false;
        if let Some(queue) = self.queue.get() {
            match models::job::find_active_scan_probe_jobs(
                &self.pool,
                SCAN_ORIGIN,
                library_id.as_str(),
                generation,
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
                                        Ordering::Release,
                                        Ordering::Relaxed,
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
            probe_maybe_finalize(
                &self.counters,
                library_id,
                &self.write_actor,
                self.events.as_ref(),
            )
            .await;
        } else if cancelled_any {
            self.write_probe_status_if_running(library_id, "cancelled")
                .await;
        }
    }

    pub(super) async fn write_probe_status_if_running(&self, library_id: &LibraryId, status: &str) {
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
        let config: ProbeJobConfig = serde_json::from_value(ctx.config.clone())
            .map_err(|e| JobError::new(format!("invalid probe job config: {e}")))?;
        let library_id = LibraryId::parse_str(&config.library_id)
            .map_err(|e| JobError::new(format!("invalid probe library id: {e}")))?;
        let generation = config.generation;
        let tracked = config.tracked;

        // Arm the reservation guard before any fallible work so an early return
        // or panic always releases `pending_jobs` for this run.
        let candidate = probe_counters_for(&self.counters, &library_id);
        let mut tracked_guard =
            if tracked && candidate.generation.load(Ordering::Acquire) == generation {
                Some(TrackedJobGuard::new(
                    self,
                    Arc::clone(&candidate),
                    library_id.clone(),
                    generation,
                ))
            } else {
                None
            };

        let subject = ctx
            .subject
            .as_deref()
            .ok_or_else(|| JobError::new("probe job requires an item subject"))?;
        let item_id = ItemId::parse_str(subject).map_err(|e| JobError::new(e.to_string()))?;
        let item = models::media_item::find_by_id(&self.pool, item_id.clone())
            .await
            .map_err(|e| JobError::new(format!("load media item: {e}")))?;
        let lid = item.library_id.clone();
        let c = probe_counters_for(&self.counters, &lid);
        if generation != c.generation.load(Ordering::Acquire) {
            // A newer scan reset the counters — this job is stale. The reset
            // zeroed pending_jobs for the new run, so this old task must not
            // decrement it or finalize the new run.
            return Ok(JobOutcome {
                summary: Some("skipped — superseded by a newer scan".to_owned()),
            });
        }
        if ctx.is_cancelled() {
            if let Some(guard) = tracked_guard.take() {
                guard.finish().await;
            }
            return Ok(JobOutcome {
                summary: Some("probe cancelled".to_owned()),
            });
        }

        let outcome = self
            .probe_input(
                ProbeInput {
                    library_id: lid.clone(),
                    item_id: item.id.clone(),
                    path: item.path.clone(),
                    mtime: item.mtime,
                    size: item.size,
                },
                ctx.cancel.cancellation_token(),
            )
            .await;
        // A cancelled probe is not a failure: a later pass retries the item.
        if matches!(&outcome, ProbeOutcome::Cancelled) {
            if let Some(guard) = tracked_guard.take() {
                guard.finish().await;
            }
            return Ok(JobOutcome {
                summary: Some("probe cancelled".to_owned()),
            });
        }
        if tracked {
            match &outcome {
                ProbeOutcome::Probed => {
                    c.probed.fetch_add(1, Ordering::Release);
                }
                ProbeOutcome::AlreadyFresh => {
                    c.already_fresh.fetch_add(1, Ordering::Release);
                }
                ProbeOutcome::Failed(failure) => {
                    c.failed.fetch_add(1, Ordering::Release);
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

            let done = c.total_processed.fetch_add(1, Ordering::Release) + 1;
            let total = c.enqueued_total.load(Ordering::Acquire);
            let interval = crate::util::progress_interval(done);
            if let Some(guard) = tracked_guard.as_mut() {
                guard.mark_accounted();
            }
            // Non-terminal ticks can reach done == total while more enqueueing
            // or finalization is pending; the UI keys completion off
            // `run_complete`, and finalization publishes the terminal tick only
            // after the DB write lands.
            if (done.is_multiple_of(interval) || done >= total)
                && let Some(bus) = &self.events
            {
                bus.publish(&ProbeBatchProgress {
                    library_id: lid.clone(),
                    done,
                    total,
                    probed: c.probed.load(Ordering::Relaxed),
                    already_fresh: c.already_fresh.load(Ordering::Relaxed),
                    failed: c.failed.load(Ordering::Relaxed),
                    run_complete: false,
                })
                .await;
            }
            if let Some(guard) = tracked_guard.take() {
                guard.finish().await;
            }
        }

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
                    run_complete: false,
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
    // Keep serving old summaries, but refresh them once when probe rules change.
    if let Ok(Some(existing)) =
        models::technical_info::find_optional_by_media_item_id(pool, input.item_id.clone()).await
        && input.mtime <= existing.updated_at
        && let Ok(Some(state)) =
            models::probe_state::find_by_media_item_id(pool, input.item_id.clone()).await
        && state.probe_version == mariner_types::PROBE_VERSION
        && state.source_mtime == input.mtime
        && state.source_size == input.size
        && state.state == models::probe_state::ProbeState::Ok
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
                ..Default::default()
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
    async fn previous_success_is_refreshed_once_without_a_file_change() {
        let db = test_support::test_db().await;
        let dir = TempDir::new().unwrap();
        let (library, item) = setup_item(&db.handle, &dir, "legacy.mkv").await;
        let (reply, result) = oneshot::channel();
        db.handle
            .send_low(WriteCommand::ProbeItem {
                item_id: item.id.clone(),
                library_id: library.clone(),
                probed: Box::default(),
                source_mtime: item.mtime,
                source_size: item.size,
                probe_version: mariner_types::PROBE_VERSION - 1,
                reply,
            })
            .await
            .unwrap();
        result.await.unwrap().unwrap();
        let svc = ProbeService::new_for_test(db.pool.clone(), 1, db.handle.clone())
            .await
            .with_runner(Arc::new(OkProbeRunner {
                calls: AtomicUsize::new(0),
            }));
        assert_eq!(svc.scan_candidate_count(&library).await.unwrap(), 1);
        let items = svc
            .probe_candidates_page(&library, None, 100)
            .await
            .unwrap();
        assert_eq!(items[0].id, item.id);
        let inputs = [ProbeInput {
            library_id: library.clone(),
            item_id: item.id,
            path: item.path,
            mtime: item.mtime,
            size: item.size,
        }];
        assert_eq!(svc.probe_batch(&inputs).await.probed, 1);
        assert_eq!(svc.scan_candidate_count(&library).await.unwrap(), 0);
        assert_eq!(svc.probe_batch(&inputs).await.already_fresh, 1);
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

    async fn wait_inactive(svc: &ProbeService, lib_id: &LibraryId) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while svc.active(lib_id) {
            assert!(
                tokio::time::Instant::now() <= deadline,
                "probe run never became inactive"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    async fn wait_queue_idle(queue: &crate::services::QueueService) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let summary = queue.summary().await.expect("queue summary");
            if summary.queued == 0 && summary.running == 0 {
                return;
            }
            assert!(
                tokio::time::Instant::now() <= deadline,
                "queue never drained: {summary:?}"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    async fn wait_library_status(
        pool: &SqlitePool,
        lib_id: &LibraryId,
        status: PipelineStatus,
    ) -> library::Library {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let stored = library::find_by_id(pool, lib_id.clone())
                .await
                .expect("find library");
            if stored.probe_status == status {
                return stored;
            }
            assert!(
                tokio::time::Instant::now() <= deadline,
                "probe_status never reached {status:?}; last {:?}",
                stored.probe_status
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    async fn with_queue_capped(
        db: &crate::test_support::TestDb,
        svc: ProbeService,
        max_queued_jobs: i64,
    ) -> (ProbeService, crate::services::QueueService) {
        let blocker = crate::services::Job::new("test_blocker", "Test blocker")
            .queue(crate::services::QueuePolicy::new())
            .on(|_ctx| async move { Ok(crate::services::JobOutcome::default()) })
            .executor();
        let queue = crate::services::QueueService::new(
            db.pool.clone(),
            crate::services::ExecutorRegistry::from_jobs(vec![
                crate::services::ops::jobs::scheduler::probe_job(svc.clone()),
                blocker,
            ]),
        )
        .with_write_actor(db.handle.clone())
        .with_config(crate::services::QueueConfig {
            max_concurrent: 8,
            retry_base_seconds: 0,
        })
        .with_max_queued_jobs(max_queued_jobs);
        (svc.with_queue(queue.clone()), queue)
    }

    async fn fresh_capped_probe(
        db: &crate::test_support::TestDb,
        runner: Arc<dyn ProbeRunner>,
        max_concurrent: usize,
        max_queued_jobs: i64,
    ) -> (ProbeService, crate::services::QueueService) {
        let svc = ProbeService::new_for_test(db.pool.clone(), max_concurrent, db.handle.clone())
            .await
            .with_runner(runner);
        with_queue_capped(db, svc, max_queued_jobs).await
    }

    async fn setup_library_items(
        handle: &mariner_db::write_actor::WriteActorHandle,
        dir: &TempDir,
        library_name: &str,
        filenames: &[&str],
    ) -> (LibraryId, Vec<media_item::MediaItem>) {
        let t = test_support::now_secs();
        let lib = test_support::seed_library(handle, library_name, LibraryType::Movie, "").await;
        let mut items = Vec::with_capacity(filenames.len());
        for filename in filenames {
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
            items.push(item);
        }
        (lib.id, items)
    }

    fn probe_input(lib_id: &LibraryId, item: &media_item::MediaItem) -> ProbeInput {
        ProbeInput {
            library_id: lib_id.clone(),
            item_id: item.id.clone(),
            path: item.path.clone(),
            mtime: item.mtime,
            size: item.size,
        }
    }

    async fn stamp_probe_running(
        handle: &mariner_db::write_actor::WriteActorHandle,
        lib_id: &LibraryId,
        total: i64,
    ) {
        handle
            .update(
                mariner_db::write_actor::WritePriority::Low,
                mariner_db::write_actor::TableName::Libraries,
                vec!["probe_status", "probe_total"],
                vec![
                    mariner_db::write_actor::SqlValue::text("running"),
                    mariner_db::write_actor::SqlValue::integer(total),
                ],
                vec!["id"],
                vec![mariner_db::write_actor::SqlValue::text(lib_id.as_str())],
            )
            .await
            .expect("stamp running");
    }

    struct GatedOkRunner {
        gate: Arc<tokio::sync::Semaphore>,
    }

    #[async_trait::async_trait]
    impl ProbeRunner for GatedOkRunner {
        async fn probe(&self, _path: &Path) -> Result<ProbedTechnicalInfo, ProbeError> {
            let _permit = self
                .gate
                .acquire()
                .await
                .map_err(|_| ProbeError::Cancelled)?;
            Ok(ProbedTechnicalInfo::default())
        }
    }

    /// A tracked run publishes one terminal tick after the persisted status
    /// write lands; the earlier done==total tick is not terminal.
    #[tokio::test]
    async fn queue_run_publishes_terminal_event_after_status_write() {
        use crate::events::{EventBus, EventSubscriber, ProbeBatchProgress};

        #[derive(Clone)]
        struct TerminalCapture {
            pool: SqlitePool,
            ticks: Arc<Mutex<Vec<ProbeBatchProgress>>>,
            terminals: Arc<Mutex<Vec<(ProbeBatchProgress, PipelineStatus)>>>,
        }

        #[async_trait::async_trait]
        impl EventSubscriber for TerminalCapture {
            fn interested_in(&self, event: &dyn crate::events::DomainEvent) -> bool {
                event.event_name() == ProbeBatchProgress::EVENT_NAME
            }

            async fn handle(&self, event: &dyn crate::events::DomainEvent) {
                let Some(progress) = event.as_any().downcast_ref::<ProbeBatchProgress>() else {
                    return;
                };
                self.ticks
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .push(progress.clone());
                if progress.run_complete {
                    let stored = library::find_by_id(&self.pool, progress.library_id.clone())
                        .await
                        .expect("status at terminal event");
                    self.terminals
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .push((progress.clone(), stored.probe_status));
                }
            }
        }

        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let dir = TempDir::new().expect("temp dir");
        let (lib_id, item) = setup_item(&handle, &dir, "movie.mkv").await;

        let ticks = Arc::new(Mutex::new(Vec::new()));
        let terminals = Arc::new(Mutex::new(Vec::new()));
        let mut bus = EventBus::new();
        bus.subscribe(TerminalCapture {
            pool: pool.clone(),
            ticks: ticks.clone(),
            terminals: terminals.clone(),
        });

        let svc = ProbeService::new_for_test(pool.clone(), 1, handle.clone())
            .await
            .with_runner(Arc::new(OkProbeRunner {
                calls: AtomicUsize::new(0),
            }))
            .with_events(bus);
        let (svc, _queue) = with_queue(&db, svc).await;

        let run = svc.note_run_started(&lib_id);
        stamp_probe_running(&handle, &lib_id, 1).await;
        assert_eq!(
            svc.enqueue_scan_probes(vec![probe_input(&lib_id, &item)])
                .await,
            1
        );
        run.seal().await;

        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            if !terminals
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .is_empty()
            {
                break;
            }
            assert!(
                tokio::time::Instant::now() <= deadline,
                "terminal probe event never published"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }

        let terminal_snapshot = terminals.lock().unwrap_or_else(|e| e.into_inner()).clone();
        assert_eq!(terminal_snapshot.len(), 1, "exactly one terminal tick");
        let (terminal, status_at_event) = &terminal_snapshot[0];
        assert_eq!(terminal.done, 1);
        assert_eq!(terminal.total, 1);
        assert!(terminal.run_complete);
        assert_eq!(
            *status_at_event,
            PipelineStatus::Done,
            "terminal event must follow the persisted status write"
        );

        let ticks = ticks.lock().unwrap_or_else(|e| e.into_inner());
        assert!(
            ticks
                .iter()
                .any(|tick| tick.done == tick.total && !tick.run_complete),
            "the per-item done==total tick must be non-terminal: {ticks:?}"
        );
    }

    /// If the persisted status write matches no row, no terminal marker is
    /// published: the UI must not be told a run finished when the status is
    /// still non-running.
    #[tokio::test]
    async fn queue_run_suppresses_terminal_event_when_status_write_misses() {
        use crate::events::{EventBus, EventSubscriber, ProbeBatchProgress};

        #[derive(Clone)]
        struct TerminalCapture {
            terminals: Arc<Mutex<Vec<ProbeBatchProgress>>>,
        }

        #[async_trait::async_trait]
        impl EventSubscriber for TerminalCapture {
            fn interested_in(&self, event: &dyn crate::events::DomainEvent) -> bool {
                event.event_name() == ProbeBatchProgress::EVENT_NAME
            }

            async fn handle(&self, event: &dyn crate::events::DomainEvent) {
                let Some(progress) = event.as_any().downcast_ref::<ProbeBatchProgress>() else {
                    return;
                };
                if progress.run_complete {
                    self.terminals
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .push(progress.clone());
                }
            }
        }

        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let dir = TempDir::new().expect("temp dir");
        let (lib_id, item) = setup_item(&handle, &dir, "movie.mkv").await;

        let terminals = Arc::new(Mutex::new(Vec::new()));
        let mut bus = EventBus::new();
        bus.subscribe(TerminalCapture {
            terminals: terminals.clone(),
        });
        let svc = ProbeService::new_for_test(pool.clone(), 1, handle.clone())
            .await
            .with_runner(Arc::new(OkProbeRunner {
                calls: AtomicUsize::new(0),
            }))
            .with_events(bus);
        let (svc, queue) = with_queue(&db, svc).await;

        // Leave probe_status non-running so the guarded terminal write matches
        // zero rows.
        let run = svc.note_run_started(&lib_id);
        assert_eq!(
            svc.enqueue_scan_probes(vec![probe_input(&lib_id, &item)])
                .await,
            1
        );
        run.seal().await;
        wait_job_status(&queue, JOB_KIND, crate::JobStatus::Succeeded).await;

        assert!(
            terminals
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .is_empty(),
            "terminal tick must not publish when the persisted write matched no row"
        );
        let stored = library::find_by_id(&pool, lib_id.clone())
            .await
            .expect("find library");
        assert_eq!(stored.probe_status, PipelineStatus::Idle);
        assert!(svc.active(&lib_id), "failed write keeps the run active");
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
        let run = svc.note_run_started(&lib_id);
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
        svc.enqueue_probes(vec![ProbeInput {
            library_id: lib_id.clone(),
            item_id: item.id.clone(),
            path: item.path.clone(),
            mtime: item.mtime,
            size: item.size,
        }])
        .await;
        run.seal().await;

        let stored = wait_library_status(&pool, &lib_id, PipelineStatus::Done).await;
        assert_eq!(stored.probe_status, PipelineStatus::Done);
        assert_eq!(stored.probe_done, 1);
        assert_eq!(stored.probe_total, 1);
        assert_eq!(stored.probe_failed, 0);
        wait_inactive(&svc, &lib_id).await;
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

        let run = svc.note_run_started(&lib_id);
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
        let mid = library::find_by_id(&pool, lib_id.clone())
            .await
            .expect("find library");
        assert_eq!(
            mid.probe_status,
            PipelineStatus::Running,
            "cancel while enqueue is open waits for the seal"
        );
        assert!(svc.active(&lib_id));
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
        run.seal().await;
        let stored = wait_library_status(&pool, &lib_id, PipelineStatus::Cancelled).await;
        assert_eq!(stored.probe_status, PipelineStatus::Cancelled);
        assert_eq!(stored.probe_done, 0);
        assert_eq!(stored.probe_total, 0);
        wait_inactive(&svc, &lib_id).await;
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

        let run = svc.note_run_started(&lib_id);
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
        run.seal().await;
        let id = wait_job_status(&queue, JOB_KIND, crate::JobStatus::Running).await;

        svc.cancel_run(&lib_id).await;
        queue
            .cancel(&id, None, true)
            .await
            .expect("cancel running job");

        let stored = wait_library_status(&pool, &lib_id, PipelineStatus::Cancelled).await;
        assert_eq!(stored.probe_done, 0);
        assert_eq!(stored.probe_total, 1);
        wait_inactive(&svc, &lib_id).await;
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

        let run = svc.note_run_started(&lib_id);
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
        run.seal().await;

        tokio::time::timeout(Duration::from_secs(5), started.acquire())
            .await
            .expect("first probe should start")
            .expect("semaphore open")
            .forget();

        svc.cancel_run(&lib_id).await;
        gate.add_permits(1);

        let stored = wait_library_status(&pool, &lib_id, PipelineStatus::Cancelled).await;
        assert_eq!(stored.probe_done, 1, "in-flight probe finished");
        assert_eq!(stored.probe_total, 2, "queued probe was skipped");
        wait_inactive(&svc, &lib_id).await;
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

    /// A job finishing while the enqueue phase is still open must wait for the
    /// seal before finalizing; otherwise later candidates would be dropped from
    /// accounting or the run would stick at running.
    #[tokio::test]
    async fn early_job_completion_waits_for_the_enqueue_seal() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let dir = TempDir::new().expect("temp dir");
        let (lib_id, items) =
            setup_library_items(&handle, &dir, "early-seal", &["a.mkv", "b.mkv"]).await;

        let svc = ProbeService::new_for_test(pool.clone(), 1, handle.clone())
            .await
            .with_runner(Arc::new(OkProbeRunner {
                calls: AtomicUsize::new(0),
            }));
        let (svc, queue) = with_queue(&db, svc).await;

        let run = svc.note_run_started(&lib_id);
        stamp_probe_running(&handle, &lib_id, 2).await;
        assert_eq!(
            svc.enqueue_scan_probes(vec![probe_input(&lib_id, &items[0])])
                .await,
            1
        );

        // The first job finishes before the second candidate is fed and before
        // the orchestrator seals the run.
        wait_job_status(&queue, JOB_KIND, crate::JobStatus::Succeeded).await;
        let stored = library::find_by_id(&pool, lib_id.clone())
            .await
            .expect("find library");
        assert_eq!(
            stored.probe_status,
            PipelineStatus::Running,
            "finalization must wait for the seal"
        );
        assert!(svc.active(&lib_id));

        assert_eq!(
            svc.enqueue_scan_probes(vec![probe_input(&lib_id, &items[1])])
                .await,
            1
        );
        run.seal().await;

        let stored = wait_library_status(&pool, &lib_id, PipelineStatus::Done).await;
        assert_eq!(stored.probe_done, 2);
        assert_eq!(stored.probe_total, 2);
        assert_eq!(stored.probe_failed, 0);
        wait_inactive(&svc, &lib_id).await;
        for item in &items {
            assert!(
                models::technical_info::find_optional_by_media_item_id(&pool, item.id.clone())
                    .await
                    .expect("query")
                    .is_some(),
                "both accepted items must be probed"
            );
        }
    }

    /// A queue cap smaller than the candidate set finalizes with counters for
    /// accepted work only, leaves the remainder discoverable, and repeated
    /// rescans finish every item.
    #[tokio::test]
    async fn partial_enqueue_finalizes_accepted_counters_and_rescans_recover_remaining() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let dir = TempDir::new().expect("temp dir");
        let (lib_id, items) = setup_library_items(
            &handle,
            &dir,
            "partial-enqueue",
            &["a.mkv", "b.mkv", "c.mkv", "d.mkv", "e.mkv"],
        )
        .await;

        let gate = Arc::new(tokio::sync::Semaphore::new(0));
        let mut remaining = items;
        for (expected_accepted, expected_remaining) in [(2usize, 3usize), (2, 1), (1, 0)] {
            // A fresh, not-yet-started queue keeps dispatch out of the enqueue
            // loop, so the cap check sees a stable queued+running count.
            let (svc, queue) =
                fresh_capped_probe(&db, Arc::new(GatedOkRunner { gate: gate.clone() }), 4, 2).await;
            let run = svc.note_run_started(&lib_id);
            stamp_probe_running(&handle, &lib_id, remaining.len() as i64).await;
            let tasks: Vec<ProbeInput> = remaining
                .iter()
                .map(|item| probe_input(&lib_id, item))
                .collect();
            assert_eq!(svc.enqueue_scan_probes(tasks).await, expected_accepted);
            run.seal().await;
            gate.add_permits(expected_accepted);
            queue.start().await.expect("queue starts");

            let stored = wait_library_status(&pool, &lib_id, PipelineStatus::Done).await;
            assert_eq!(stored.probe_done, expected_accepted as i64);
            assert_eq!(stored.probe_total, expected_accepted as i64);
            assert_eq!(stored.probe_failed, 0);
            wait_inactive(&svc, &lib_id).await;
            wait_queue_idle(&queue).await;
            queue.shutdown().await;

            remaining = media_item::find_probe_needing_by_library_id(&pool, lib_id.clone())
                .await
                .expect("probe candidates");
            assert_eq!(
                remaining.len(),
                expected_remaining,
                "unaccepted items stay discoverable for the next scan"
            );
        }
        assert!(remaining.is_empty(), "repeated rescans probe every item");
    }

    /// Zero accepted jobs still reaches a terminal `done` state at 0/0/0, and a
    /// later scan can claim the unprobed items once capacity frees up.
    #[tokio::test]
    async fn zero_accepted_run_finalizes_done_and_a_later_scan_recovers() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let dir = TempDir::new().expect("temp dir");
        let (lib_id, items) =
            setup_library_items(&handle, &dir, "zero-accepted", &["a.mkv", "b.mkv"]).await;

        let (svc, queue) = fresh_capped_probe(
            &db,
            Arc::new(OkProbeRunner {
                calls: AtomicUsize::new(0),
            }),
            1,
            1,
        )
        .await;

        // Fill the only queue slot with unrelated queued work before the run.
        let blocker = queue
            .enqueue(crate::services::EnqueueRequest::new("test_blocker"))
            .await
            .expect("prefill queue");
        let _blocker_id = match blocker {
            crate::services::EnqueueOutcome::Created(job) => job.id,
            crate::services::EnqueueOutcome::Existing(job) => job.id,
        };

        let run = svc.note_run_started(&lib_id);
        stamp_probe_running(&handle, &lib_id, 2).await;
        let tasks: Vec<ProbeInput> = items.iter().map(|i| probe_input(&lib_id, i)).collect();
        assert_eq!(
            svc.enqueue_scan_probes(tasks).await,
            0,
            "a full queue accepts nothing"
        );
        run.seal().await;

        let stored = wait_library_status(&pool, &lib_id, PipelineStatus::Done).await;
        assert_eq!(stored.probe_done, 0);
        assert_eq!(stored.probe_total, 0);
        assert_eq!(stored.probe_failed, 0);
        wait_inactive(&svc, &lib_id).await;

        // Drain the blocker and stop that queue before the next scan.
        queue.start().await.expect("queue starts");
        wait_job_status(&queue, "test_blocker", crate::JobStatus::Succeeded).await;
        queue.shutdown().await;

        let (svc, queue) = fresh_capped_probe(
            &db,
            Arc::new(OkProbeRunner {
                calls: AtomicUsize::new(0),
            }),
            1,
            1,
        )
        .await;
        let run = svc.note_run_started(&lib_id);
        stamp_probe_running(&handle, &lib_id, 2).await;
        let tasks: Vec<ProbeInput> = items.iter().map(|i| probe_input(&lib_id, i)).collect();
        assert_eq!(svc.enqueue_scan_probes(tasks).await, 1);
        run.seal().await;
        queue.start().await.expect("queue starts");

        let stored = wait_library_status(&pool, &lib_id, PipelineStatus::Done).await;
        assert_eq!(stored.probe_done, 1);
        assert_eq!(stored.probe_total, 1);
        wait_inactive(&svc, &lib_id).await;
        wait_queue_idle(&queue).await;
        queue.shutdown().await;

        let remaining = media_item::find_probe_needing_by_library_id(&pool, lib_id.clone())
            .await
            .expect("probe candidates");
        assert_eq!(remaining.len(), 1);

        let (svc, queue) = fresh_capped_probe(
            &db,
            Arc::new(OkProbeRunner {
                calls: AtomicUsize::new(0),
            }),
            1,
            1,
        )
        .await;
        let run = svc.note_run_started(&lib_id);
        stamp_probe_running(&handle, &lib_id, 1).await;
        assert_eq!(
            svc.enqueue_scan_probes(vec![probe_input(&lib_id, &remaining[0])])
                .await,
            1
        );
        run.seal().await;
        queue.start().await.expect("queue starts");

        wait_library_status(&pool, &lib_id, PipelineStatus::Done).await;
        wait_inactive(&svc, &lib_id).await;
        wait_queue_idle(&queue).await;
        queue.shutdown().await;
        let remaining = media_item::find_probe_needing_by_library_id(&pool, lib_id)
            .await
            .expect("probe candidates");
        assert!(remaining.is_empty(), "later scans probed both items");
    }

    /// An on-demand probe created while a scan run is open reserves counters on
    /// that run; the scan's dedupe-coalesced candidate is counted once and the
    /// job's completion finalizes the run.
    #[tokio::test]
    async fn same_generation_on_demand_probe_coalesces_into_the_scan_run() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let dir = TempDir::new().expect("temp dir");
        let (lib_id, items) = setup_library_items(&handle, &dir, "coalesce", &["a.mkv"]).await;

        let gate = Arc::new(tokio::sync::Semaphore::new(0));
        let svc = ProbeService::new_for_test(pool.clone(), 1, handle.clone())
            .await
            .with_runner(Arc::new(GatedOkRunner { gate: gate.clone() }));
        let (svc, queue) = with_queue_capped(&db, svc, 10).await;

        let run = svc.note_run_started(&lib_id);
        stamp_probe_running(&handle, &lib_id, 1).await;
        assert_eq!(
            svc.enqueue_probes(vec![probe_input(&lib_id, &items[0])])
                .await,
            1,
            "the on-demand probe reserves the active scan run counters"
        );
        assert_eq!(
            svc.enqueue_scan_probes(vec![probe_input(&lib_id, &items[0])])
                .await,
            0,
            "the scan candidate coalesces with the active on-demand job"
        );
        run.seal().await;

        queue.start().await.expect("queue starts");
        gate.add_permits(1);

        let stored = wait_library_status(&pool, &lib_id, PipelineStatus::Done).await;
        assert_eq!(stored.probe_done, 1);
        assert_eq!(stored.probe_total, 1);
        assert_eq!(stored.probe_failed, 0);
        wait_inactive(&svc, &lib_id).await;

        let (rows, _) = queue
            .list(mariner_db::models::job::JobFilter {
                kind: Some(JOB_KIND.to_owned()),
                ..mariner_db::models::job::JobFilter::default()
            })
            .await
            .expect("list jobs");
        assert_eq!(rows.len(), 1, "coalescing must not create a duplicate job");
        assert!(
            models::technical_info::find_optional_by_media_item_id(&pool, items[0].id.clone())
                .await
                .expect("query")
                .is_some(),
            "the coalesced job probes and stores the item"
        );
    }

    /// The terminal probe progress event is published only after the terminal
    /// DB status and counters are written, so SSE invalidation sees `done`.
    #[tokio::test]
    async fn terminal_progress_event_follows_the_terminal_status_write() {
        use crate::events::{DomainEvent, EventSubscriber, ProbeBatchProgress};
        use std::sync::Mutex;

        type Seen = Vec<(String, i64, i64, u64, u64)>;

        #[derive(Clone)]
        struct StatusAtEvent {
            pool: SqlitePool,
            lib_id: LibraryId,
            seen: Arc<Mutex<Seen>>,
        }

        #[async_trait::async_trait]
        impl EventSubscriber for StatusAtEvent {
            fn interested_in(&self, event: &dyn DomainEvent) -> bool {
                event.event_name() == ProbeBatchProgress::EVENT_NAME
            }

            async fn handle(&self, event: &dyn DomainEvent) {
                let progress = event
                    .as_any()
                    .downcast_ref::<ProbeBatchProgress>()
                    .expect("downcast");
                if progress.library_id != self.lib_id {
                    return;
                }
                let stored = library::find_by_id(&self.pool, self.lib_id.clone())
                    .await
                    .expect("find library");
                self.seen.lock().unwrap_or_else(|e| e.into_inner()).push((
                    stored.probe_status.as_str().to_owned(),
                    stored.probe_done,
                    stored.probe_total,
                    progress.done,
                    progress.total,
                ));
            }
        }

        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let dir = TempDir::new().expect("temp dir");
        let (lib_id, items) = setup_library_items(&handle, &dir, "event-order", &["a.mkv"]).await;

        let mut bus = EventBus::new();
        let recorder = StatusAtEvent {
            pool: pool.clone(),
            lib_id: lib_id.clone(),
            seen: Arc::new(Mutex::new(Vec::new())),
        };
        bus.subscribe(recorder.clone());
        let svc = ProbeService::new_for_test(pool.clone(), 1, handle.clone())
            .await
            .with_runner(Arc::new(OkProbeRunner {
                calls: AtomicUsize::new(0),
            }))
            .with_events(bus);
        let (svc, _queue) = with_queue(&db, svc).await;

        let run = svc.note_run_started(&lib_id);
        stamp_probe_running(&handle, &lib_id, 1).await;
        assert_eq!(
            svc.enqueue_scan_probes(vec![probe_input(&lib_id, &items[0])])
                .await,
            1
        );
        run.seal().await;
        wait_library_status(&pool, &lib_id, PipelineStatus::Done).await;
        wait_inactive(&svc, &lib_id).await;

        let seen = recorder
            .seen
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let last = seen.last().expect("terminal progress event published");
        assert_eq!(last.0, "done", "DB status is terminal at event time");
        assert_eq!(last.1, 1);
        assert_eq!(last.2, 1);
        assert_eq!(last.3, 1);
        assert_eq!(last.4, 1);
    }

    /// A tracked job that fails before probing (media item load error) still
    /// releases its reservation and finalizes the run as a processed failure.
    #[tokio::test]
    async fn tracked_job_load_failure_releases_reservation_and_finalizes() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let dir = TempDir::new().expect("temp dir");
        let (lib_id, items) = setup_library_items(&handle, &dir, "load-failure", &["a.mkv"]).await;

        let svc = ProbeService::new_for_test(pool.clone(), 1, handle.clone())
            .await
            .with_runner(Arc::new(OkProbeRunner {
                calls: AtomicUsize::new(0),
            }));
        let (svc, queue) = with_queue_capped(&db, svc, 10).await;
        let run = svc.note_run_started(&lib_id);
        stamp_probe_running(&handle, &lib_id, 1).await;
        assert_eq!(
            svc.enqueue_scan_probes(vec![probe_input(&lib_id, &items[0])])
                .await,
            1
        );
        run.seal().await;

        // Remove the item before the job runs so `run_job` exits at the load.
        media_item::delete(&handle, items[0].id.clone())
            .await
            .expect("delete item");
        queue.start().await.expect("queue starts");
        wait_job_status(&queue, JOB_KIND, crate::JobStatus::Failed).await;

        let stored = wait_library_status(&pool, &lib_id, PipelineStatus::Done).await;
        assert_eq!(stored.probe_done, 1);
        assert_eq!(stored.probe_total, 1);
        assert_eq!(stored.probe_failed, 1);
        wait_inactive(&svc, &lib_id).await;
    }

    /// Dropping an unsealed run guard still seals and finalizes the run.
    #[tokio::test]
    async fn dropping_run_guard_seals_and_finalizes() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let dir = TempDir::new().expect("temp dir");
        let (lib_id, items) = setup_library_items(&handle, &dir, "guard-seal", &["a.mkv"]).await;

        let svc = ProbeService::new_for_test(pool.clone(), 1, handle.clone())
            .await
            .with_runner(Arc::new(OkProbeRunner {
                calls: AtomicUsize::new(0),
            }));
        let (svc, queue) = with_queue(&db, svc).await;
        let run = svc.note_run_started(&lib_id);
        stamp_probe_running(&handle, &lib_id, 1).await;
        assert_eq!(
            svc.enqueue_scan_probes(vec![probe_input(&lib_id, &items[0])])
                .await,
            1
        );
        drop(run);

        let stored = wait_library_status(&pool, &lib_id, PipelineStatus::Done).await;
        assert_eq!(stored.probe_done, 1);
        assert_eq!(stored.probe_total, 1);
        wait_inactive(&svc, &lib_id).await;
        wait_queue_idle(&queue).await;
    }

    /// Cancelling while the enqueue is still open leaves the run open until the
    /// seal, then finalizes cancelled with the accepted counter total.
    #[tokio::test]
    async fn cancel_while_enqueue_open_finalizes_cancelled_with_accepted_total() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let dir = TempDir::new().expect("temp dir");
        let (lib_id, items) =
            setup_library_items(&handle, &dir, "open-cancel", &["a.mkv", "b.mkv"]).await;

        let svc = ProbeService::new_for_test(pool.clone(), 1, handle.clone())
            .await
            .with_runner(Arc::new(OkProbeRunner {
                calls: AtomicUsize::new(0),
            }));
        let (svc, queue) = with_queue_capped(&db, svc, 10).await;
        let run = svc.note_run_started(&lib_id);
        stamp_probe_running(&handle, &lib_id, 2).await;
        let tasks: Vec<ProbeInput> = items.iter().map(|i| probe_input(&lib_id, i)).collect();
        assert_eq!(svc.enqueue_scan_probes(tasks).await, 2);

        svc.cancel_run(&lib_id).await;
        let mid = library::find_by_id(&pool, lib_id.clone())
            .await
            .expect("find library");
        assert_eq!(mid.probe_status, PipelineStatus::Running);
        assert!(svc.active(&lib_id));

        run.seal().await;
        let stored = wait_library_status(&pool, &lib_id, PipelineStatus::Cancelled).await;
        assert_eq!(stored.probe_done, 0);
        assert_eq!(stored.probe_total, 2);
        assert_eq!(stored.probe_failed, 0);
        wait_inactive(&svc, &lib_id).await;

        let (rows, _) = queue
            .list(mariner_db::models::job::JobFilter {
                kind: Some(JOB_KIND.to_owned()),
                ..mariner_db::models::job::JobFilter::default()
            })
            .await
            .expect("list jobs");
        assert_eq!(rows.len(), 2);
        assert!(
            rows.iter()
                .all(|row| row.status == crate::JobStatus::Cancelled),
            "queued scan jobs cancel while the enqueue phase is open"
        );
    }

    /// A failed terminal status write must not publish the terminal progress
    /// event and must leave the run active rather than claiming done.
    #[tokio::test]
    async fn failed_terminal_write_publishes_no_event_and_keeps_run_active() {
        use crate::events::{DomainEvent, EventSubscriber, ProbeBatchProgress};
        use std::sync::Mutex;

        #[derive(Clone)]
        struct CountProbeEvents {
            count: Arc<Mutex<usize>>,
        }

        #[async_trait::async_trait]
        impl EventSubscriber for CountProbeEvents {
            fn interested_in(&self, event: &dyn DomainEvent) -> bool {
                event.event_name() == ProbeBatchProgress::EVENT_NAME
            }

            async fn handle(&self, _event: &dyn DomainEvent) {
                *self.count.lock().unwrap_or_else(|e| e.into_inner()) += 1;
            }
        }

        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let dir = TempDir::new().expect("temp dir");
        let (lib_id, _items) = setup_library_items(&handle, &dir, "failed-write", &["a.mkv"]).await;

        let mut bus = EventBus::new();
        let events = CountProbeEvents {
            count: Arc::new(Mutex::new(0)),
        };
        bus.subscribe(events.clone());
        let svc = ProbeService::new_for_test(pool.clone(), 1, handle.clone())
            .await
            .with_runner(Arc::new(OkProbeRunner {
                calls: AtomicUsize::new(0),
            }))
            .with_events(bus);
        let (svc, _queue) = with_queue(&db, svc).await;

        let run = svc.note_run_started(&lib_id);
        stamp_probe_running(&handle, &lib_id, 2).await;
        // Stop accepting writes so the terminal status write fails.
        handle.shutdown();
        run.seal().await;

        let stored = library::find_by_id(&pool, lib_id.clone())
            .await
            .expect("find library");
        assert_eq!(
            stored.probe_status,
            PipelineStatus::Running,
            "failed write leaves the persisted row untouched"
        );
        assert!(
            svc.active(&lib_id),
            "failed write leaves the run active for retry or restart recovery"
        );
        assert_eq!(
            *events.count.lock().unwrap_or_else(|e| e.into_inner()),
            0,
            "no terminal progress event without a confirmed terminal write"
        );
    }

    /// Dropping a finalization future mid-write clears active state instead of
    /// leaving every later scan rejected as busy.
    #[tokio::test]
    async fn aborted_finalization_clears_active_state() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let dir = TempDir::new().expect("temp dir");
        let (lib_id, _items) =
            setup_library_items(&handle, &dir, "aborted-finalize", &["a.mkv"]).await;

        let svc = ProbeService::new_for_test(pool.clone(), 1, handle.clone())
            .await
            .with_runner(Arc::new(OkProbeRunner {
                calls: AtomicUsize::new(0),
            }));
        let (svc, _queue) = with_queue(&db, svc).await;
        let run = svc.note_run_started(&lib_id);
        stamp_probe_running(&handle, &lib_id, 1).await;

        // Hold the write actor busy so the finalizer parks awaiting its reply.
        let (started_tx, mut started_rx) = tokio::sync::mpsc::unbounded_channel();
        let (reply_tx, _reply_rx) = tokio::sync::oneshot::channel();
        handle
            .send_low(WriteCommand::TestSlowExclusive {
                duration_ms: 300,
                started: Some(started_tx),
                reply: reply_tx,
            })
            .await
            .expect("queue slow writer command");
        tokio::time::timeout(Duration::from_secs(2), started_rx.recv())
            .await
            .expect("slow command should start")
            .expect("started signal");

        let seal = tokio::spawn(async move { run.seal().await });
        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        loop {
            let c = probe_counters_for(&svc.counters, &lib_id);
            if matches!(
                *c.phase.lock().unwrap_or_else(|e| e.into_inner()),
                RunPhase::Finalizing
            ) {
                break;
            }
            assert!(
                tokio::time::Instant::now() <= deadline,
                "finalization never started"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(svc.active(&lib_id));
        seal.abort();
        let _ = seal.await;

        assert!(
            !svc.active(&lib_id),
            "aborted finalization must not leave the run active"
        );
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
        let run = svc.note_run_started(lib_id);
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
        run.seal().await;
        accepted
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
        // The persisted Done status can be observed before the runner returns to idle.
        wait_inactive(&svc, &lib_id).await;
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

    /// A bulk scan handler that ignores cancellation is abandoned by the queue
    /// after CANCEL_UNWIND_GRACE. Its reservation guard must still release
    /// pending work and finalize the run so the library never sticks at
    /// `running` or blocks rescans.
    #[tokio::test]
    async fn cancelled_bulk_scan_releases_reservation_when_handler_exceeds_unwind_grace() {
        struct UnresponsiveRunner {
            started: Arc<tokio::sync::Semaphore>,
        }
        #[async_trait::async_trait]
        impl ProbeRunner for UnresponsiveRunner {
            async fn probe(&self, _path: &Path) -> Result<ProbedTechnicalInfo, ProbeError> {
                self.started.add_permits(1);
                tokio::time::sleep(Duration::from_secs(30)).await;
                Ok(ProbedTechnicalInfo::default())
            }
            // Intentionally use the default probe_managed: it delegates to
            // probe() and ignores the cancellation token, forcing the queue to
            // abandon this handler after its cancellation grace.
        }

        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let (lib_id, items) = seed_library_items(&pool, &handle, "stuck-cancel-movies", 2).await;
        let started = Arc::new(tokio::sync::Semaphore::new(0));
        let svc = ProbeService::new_for_test(pool.clone(), 1, handle.clone())
            .await
            .with_runner(Arc::new(UnresponsiveRunner {
                started: started.clone(),
            }));
        let (svc, queue) = with_queue(&db, svc).await;
        assert_eq!(start_bulk_run(&svc, &handle, &lib_id, items.len()).await, 1);

        tokio::time::timeout(Duration::from_secs(5), started.acquire())
            .await
            .expect("probe should start")
            .expect("semaphore open")
            .forget();

        svc.cancel_run(&lib_id).await;
        let stored = wait_library_probe_status(&pool, &lib_id, PipelineStatus::Cancelled).await;
        assert!(stored.probe_done < stored.probe_total);
        assert!(
            !svc.active(&lib_id),
            "cancelled bulk handler must not leave the run active"
        );
        assert!(
            svc.scan_candidate_count(&lib_id).await.expect("count") > 0,
            "unprobed candidates remain pending for a later scan"
        );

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
        assert_eq!(stored.probe_status, PipelineStatus::Done);
        assert_eq!(stored.probe_done, 0);
        assert_eq!(
            stored.probe_total, 0,
            "zero accepted work reported honestly"
        );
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
        let run = svc.note_run_started(&lib_id);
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
        run.seal().await;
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
        let run = svc.note_run_started(&lib_id);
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
        run.seal().await;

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
        let run = svc.note_run_started(&lib_id);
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
        run.seal().await;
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
        let run = svc.note_run_started(&lib_id);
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

        run.seal().await;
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
        let run = svc.note_run_started(&lib_id);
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
        let new_generation = c.generation.load(Ordering::Acquire);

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
        assert_eq!(c.generation.load(Ordering::Acquire), new_generation);
        assert!(svc.active(&lib_id));
        assert_eq!(c.enqueued_total.load(Ordering::Acquire), 0);
        assert_eq!(c.pending_jobs.load(Ordering::Acquire), 0);
        let stored = library::find_by_id(&pool, lib_id.clone())
            .await
            .expect("find library");
        assert_eq!(stored.probe_status, PipelineStatus::Running);
        assert_eq!(stored.probe_total, 1, "newer run total untouched");
        assert!(svc.scan_candidate_count(&lib_id).await.expect("count") > 0);
        let _ = items;

        run.seal().await;
    }
}
