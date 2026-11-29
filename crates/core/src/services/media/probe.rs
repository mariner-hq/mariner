//! Technical probing service — spawns ffprobe for media files in parallel.
//!
//! Extracted from `enrichment` (one business capability per service). The
//! enrichment orchestrator collects probe inputs during metadata processing,
//! then hands them off as a batch for parallel execution. Each
//! task independently checks freshness (mtime ≤ stored `updated_at`), spawns
//! ffprobe only when needed, and stores results. A semaphore gates concurrent
//! spawns — the default of 8 balances throughput with resource usage on typical
//! consumer storage (SSD/HDD/NAS).
//!
//! Per-probe timeout (30 s) guards against hung NFS mounts or corrupt files
//! without blocking the rest of the batch. Individual probe failures are
//! counted but never propagated — probing is best-effort derived data.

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
use tokio::sync::{Semaphore, oneshot};

/// Queue kind token for one item probe job.
pub const JOB_KIND: &str = "probe";

struct ProbeCounters {
    total_processed: AtomicU64,
    enqueued_total: AtomicU64,
    probed: AtomicU64,
    already_fresh: AtomicU64,
    failed: AtomicU64,
    generation: AtomicU64,
    /// Whether the current run has been stamped 'running' (via
    /// [`ProbeService::note_run_started`]) and awaits finalization.
    run_active: AtomicBool,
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
            run_active: AtomicBool::new(false),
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
        self.run_active.store(false, Ordering::Relaxed);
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

// ---------------------------------------------------------------------------
// Public types
// ---------------------------------------------------------------------------

/// Input for a single probe task submitted to [`ProbeService`].
#[derive(Debug, Clone)]
pub struct ProbeInput {
    pub library_id: LibraryId,
    pub item_id: ItemId,
    pub path: String,
    pub mtime: i64,
}

/// Summary after a batch probe run.
#[derive(Debug, Clone, Default)]
pub struct ProbeBatchReport {
    /// Items that were actually probed (ffprobe spawned + results stored).
    pub probed: usize,
    /// Items that already had fresh probe data (skipped — no ffprobe spawn).
    pub already_fresh: usize,
    /// Items whose probe or store failed.
    pub failed: usize,
    /// Per-item failure details — which file failed and why, so operators can
    /// find corrupt/unreadable files instead of seeing only a count.
    pub failures: Vec<ProbeFailure>,
}

/// Details about a single probe failure.
#[derive(Debug, Clone, serde::Serialize)]
pub struct ProbeFailure {
    /// The media item that failed to probe.
    pub item_id: ItemId,
    /// The item's filesystem path.
    pub path: String,
    /// Human-readable reason (ffprobe error, unreadable file, timeout, …).
    pub reason: String,
}

// ---------------------------------------------------------------------------
// Background queue work
// ---------------------------------------------------------------------------

/// Shared completion write for probe runs — the probe analog of enrichment's
/// `maybe_finalize`. Called after every task (success path) and in the panic
/// handler so a run can never get stuck at 'running'.
///
/// Single-winner via `compare_exchange` on `run_active`; the `WHERE` guard
/// (`status='running' AND probe_total=<run total>`) keeps the write
/// idempotent. Probe has no show analog — `total_processed >= enqueued_total`
/// is the only gate.
async fn probe_maybe_finalize(
    counters: &Arc<Mutex<HashMap<LibraryId, Arc<ProbeCounters>>>>,
    lid: &LibraryId,
    write_actor: &WriteActorHandle,
) {
    let c = probe_counters_for(counters, lid);
    if !c.run_active.load(Ordering::Relaxed) {
        return;
    }
    let done =
        c.total_processed.load(Ordering::Relaxed) >= c.enqueued_total.load(Ordering::Relaxed);
    if !done {
        return;
    }
    if c.run_active
        .compare_exchange(true, false, Ordering::Relaxed, Ordering::Relaxed)
        .is_err()
    {
        return;
    }

    let (tx, rx) = oneshot::channel();
    let _ = write_actor
        .send_low(WriteCommand::GenericUpdate {
            table: TableName::Libraries,
            set_columns: vec!["probe_status", "probe_done", "probe_total", "probe_failed"],
            set_values: vec![
                SqlValue::text("done"),
                SqlValue::integer(c.total_processed.load(Ordering::Relaxed) as i64),
                SqlValue::integer(c.enqueued_total.load(Ordering::Relaxed) as i64),
                SqlValue::integer(c.failed.load(Ordering::Relaxed) as i64),
            ],
            filter_columns: vec!["id", "probe_status", "probe_total"],
            filter_values: vec![
                SqlValue::text(lid.as_str()),
                SqlValue::text("running"),
                SqlValue::integer(c.enqueued_total.load(Ordering::Relaxed) as i64),
            ],
            reply: tx,
        })
        .await;
    if let Ok(Err(e)) = rx.await {
        tracing::error!(library_id = %lid, error = %e, "probe completion status write failed");
    }
}

// ---------------------------------------------------------------------------
// Service
// ---------------------------------------------------------------------------

/// Runs technical probes for media items in parallel.
///
/// # Example
///
/// ```ignore
/// let svc = ProbeService::new_for_test(pool, 8).await;
/// let report = svc.probe_batch(&[
///     ProbeInput { item_id: ItemId::new(), library_id: LibraryId::new(), path: "/mnt/media/movie.mkv".into(), mtime: 1722000000 },
/// ]).await;
/// assert_eq!(report.probed + report.already_fresh, 1);
/// ```
#[derive(Clone)]
pub struct ProbeService {
    pool: SqlitePool,
    runner: Arc<dyn ProbeRunner>,
    max_concurrent: usize,
    per_probe_timeout: Duration,
    events: Option<EventBus>,
    /// WriteActor handle — all probe writes go through the actor.
    write_actor: WriteActorHandle,
    /// Shared, so a clone captured by the job registry sees the queue attached
    /// later in boot (the queue needs the registry to exist first).
    queue: Arc<std::sync::OnceLock<QueueService>>,
    /// Per-library run counters (status, progress, completion write).
    counters: Arc<Mutex<HashMap<LibraryId, Arc<ProbeCounters>>>>,
    /// Root shutdown signal (R1). Cancels in-flight probes outside the job
    /// queue (scan batches, on-demand singles); queued probe jobs use their
    /// own job token.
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
            counters: Arc::new(Mutex::new(HashMap::new())),
            shutdown: None,
        }
    }

    /// Attach the root shutdown coordinator (R1): in-flight probes stop their
    /// ffprobe child with a bounded `SIGTERM`→`SIGKILL` and are reaped.
    pub fn with_shutdown(mut self, coordinator: crate::shutdown::ShutdownCoordinator) -> Self {
        self.shutdown = Some(coordinator);
        self
    }

    /// The token non-jobbing callers pass to the probe runner.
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

    /// Override the probe runner (e.g. a mock in tests).
    pub fn with_runner(mut self, runner: Arc<dyn ProbeRunner>) -> Self {
        self.runner = runner;
        self
    }

    /// Attach an event bus for [`ProbeBatchProgress`] reporting.
    pub fn with_events(mut self, events: EventBus) -> Self {
        self.events = Some(events);
        self
    }

    /// Override the per-probe timeout (default: 30s).
    pub fn with_per_probe_timeout(mut self, dur: Duration) -> Self {
        self.per_probe_timeout = dur;
        self
    }

    /// Current per-probe timeout (for callers that need to preserve it
    /// when rebuilding the service, e.g. `EnrichmentService::with_probe_max_concurrent`).
    pub fn per_probe_timeout(&self) -> Duration {
        self.per_probe_timeout
    }

    /// Probe a single file. Respects the freshness guard (skips if stored
    /// probe data is newer than the file's mtime). Returns the outcome.
    ///
    /// This is the per-item entry point used by the enrichment worker pool —
    /// bulk callers should use [`probe_batch`](Self::probe_batch) for better
    /// throughput via parallel spawn.
    pub async fn probe_single(&self, input: &ProbeInput) -> ProbeOutcome {
        let cancel = self.shutdown_token();
        probe_one(
            &self.pool,
            self.runner.as_ref(),
            input,
            self.per_probe_timeout,
            &self.write_actor,
            &cancel,
        )
        .await
    }

    /// Attach the on-demand queue. Shared by every clone, so the executor
    /// captured by the job registry becomes queue-aware once boot attaches it.
    pub fn with_queue(self, queue: QueueService) -> Self {
        let _ = self.queue.set(queue);
        self
    }

    /// Per-kind queue concurrency (`[enrichment] probe_max_concurrent`).
    pub fn max_concurrent(&self) -> usize {
        self.max_concurrent
    }

    /// Whether probes can be enqueued (a queue is attached).
    pub fn has_workers(&self) -> bool {
        self.queue.get().is_some()
    }

    /// Begin a tracked scan-probe run: reset the per-library counters and mark
    /// it active. **Owns the reset** — callers must not also call
    /// [`reset_counters`](Self::reset_counters). Called by the orchestrator
    /// when it writes `probe_status = 'running'`.
    pub fn note_run_started(&self, library_id: &LibraryId) {
        let c = probe_counters_for(&self.counters, library_id);
        c.reset();
        c.run_active.store(true, Ordering::Relaxed);
    }

    /// True while a tracked run is active and probes can drain it. The busy
    /// gate for re-scan rejection.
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
        probe_counters_for(&self.counters, library_id).reset();
    }

    /// Enqueue probe jobs for a batch of items. Returns the number of jobs
    /// created (an item already queued/running coalesces on its dedupe key).
    /// A full queue stops the batch — the remainder is covered by on-demand
    /// requests or a later scan.
    pub async fn enqueue_probes(&self, items: Vec<ProbeInput>) -> usize {
        let Some(queue) = self.queue.get() else {
            return 0;
        };
        let mut accepted = 0usize;
        for input in items {
            let c = probe_counters_for(&self.counters, &input.library_id);
            let generation = c.generation.load(Ordering::Relaxed);
            let request = EnqueueRequest::new(JOB_KIND)
                .subject(Some(input.item_id.to_string()))
                .config(serde_json::json!({
                    "library_id": input.library_id.to_string(),
                    "generation": generation,
                }))
                .dedupe_key(Some(format!("{JOB_KIND}:{}", input.item_id)));
            match queue.enqueue(request).await {
                Ok(outcome) => {
                    if outcome.is_created() {
                        c.enqueued_total.fetch_add(1, Ordering::Relaxed);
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

    /// Execute one queued `probe` job for one item.
    pub async fn run_job(&self, ctx: JobContext) -> Result<JobOutcome, JobError> {
        if ctx.is_cancelled() {
            return Ok(JobOutcome::default());
        }
        let subject = ctx
            .subject
            .as_deref()
            .ok_or_else(|| JobError::new("probe job requires an item subject"))?;
        let item_id = ItemId::parse_str(subject).map_err(|e| JobError::new(e.to_string()))?;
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
        if generation != c.generation.load(Ordering::Relaxed) {
            // A new scan generation reset the counters; this job is stale.
            return Ok(JobOutcome {
                summary: Some("skipped — superseded by a newer scan".to_owned()),
            });
        }

        let cancel = ctx.cancel.cancellation_token();
        let outcome = probe_one(
            &self.pool,
            self.runner.as_ref(),
            &ProbeInput {
                library_id: lid.clone(),
                item_id: item.id.clone(),
                path: item.path.clone(),
                mtime: item.mtime,
            },
            self.per_probe_timeout,
            &self.write_actor,
            &cancel,
        )
        .await;
        // A cancelled probe (shutdown / job cancel) is not a failure: the
        // queue records the verdict and the item is retried by a later pass.
        if matches!(&outcome, ProbeOutcome::Cancelled) {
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
            // Handled by the early return above; kept for exhaustiveness.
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
        probe_maybe_finalize(&self.counters, &lid, &self.write_actor).await;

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

    /// Probe a batch of items in parallel, skipping those whose stored probe
    /// data is newer than the file's mtime (probe-if-missing guard).
    ///
    /// All items in the batch must belong to the same library — the published
    /// [`ProbeBatchProgress`] events report the batch's `library_id` (taken
    /// from the first input). `enrich_library` satisfies this by construction.
    ///
    /// Returns a report aggregated across all tasks. Individual probe or store
    /// failures are counted but never propagated — probing is best-effort
    /// derived data.
    pub async fn probe_batch(&self, items: &[ProbeInput]) -> ProbeBatchReport {
        if items.is_empty() {
            return ProbeBatchReport::default();
        }
        let batch_library_id = items[0].library_id.clone();

        let semaphore = Arc::new(Semaphore::new(self.max_concurrent));
        let mut handles = Vec::with_capacity(items.len());

        for input in items {
            let pool = self.pool.clone();
            let runner = Arc::clone(&self.runner);
            let sem = Arc::clone(&semaphore);
            let timeout_dur = self.per_probe_timeout;
            let write_actor = self.write_actor.clone();
            let cancel = self.shutdown_token();
            let input = input.clone();

            handles.push(tokio::spawn(async move {
                let _permit = sem.acquire().await;
                probe_one(
                    &pool,
                    runner.as_ref(),
                    &input,
                    timeout_dur,
                    &write_actor,
                    &cancel,
                )
                .await
            }));
        }

        let mut report = ProbeBatchReport::default();

        // Progress publishing: dynamic interval — per-item for small
        // batches, throttled for larger ones.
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
                // Shutdown stopped this probe; the pass is ending anyway, so
                // the item is neither probed nor failed.
                Ok(ProbeOutcome::Cancelled) => {}
                Err(_) => {
                    // Probe task panicked — report it with the input's identity.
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

// ---------------------------------------------------------------------------
// Internal helpers
// ---------------------------------------------------------------------------

/// Outcome of a single probe attempt.
pub enum ProbeOutcome {
    Probed,
    AlreadyFresh,
    Failed(ProbeFailure),
    /// Shutdown or a job cancel stopped the probe. Not a failure: the item is
    /// retried by a later pass.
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
    // Freshness guard — skip if the stored probe row is newer than the file's
    // mtime, meaning the file hasn't changed since it was last probed.
    if let Ok(Some(existing)) =
        models::technical_info::find_optional_by_media_item_id(pool, input.item_id.clone()).await
        && input.mtime <= existing.updated_at
    {
        return ProbeOutcome::AlreadyFresh;
    }

    // The runner enforces `per_timeout` itself so it can stop and reap its
    // child; this outer bound is a safety net for an injected runner that
    // ignores the hint, and leaves room for the bounded stop.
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
    // ffprobe read the file (header/partial pass); drop its pages so a
    // full-library probe pass doesn't leave file-backed cache behind in the
    // cgroup (cgroup memory accounting counts it; see util::drop_file_page_cache).
    mariner_media::util::drop_file_page_cache(Path::new(&input.path));

    match probe_result {
        Ok(probed) => {
            let (tx, rx) = oneshot::channel();
            if write_actor
                .send_low(WriteCommand::ProbeItem {
                    item_id: input.item_id.clone(),
                    library_id: input.library_id.clone(),
                    probed: Box::new(probed),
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
        Err(e) => ProbeOutcome::Failed(ProbeFailure {
            item_id: input.item_id.clone(),
            path: input.path.clone(),
            reason: e.to_string(),
        }),
    }
}

// ---------------------------------------------------------------------------
// Test doubles (shared with enrichment tests via pub(crate))
// ---------------------------------------------------------------------------

/// Probe runner that always succeeds with fixed technical data.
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

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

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

    // ---- helpers ----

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

    // ---- tests ----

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

        // First run: probe succeeds.
        let first = svc
            .probe_batch(&[ProbeInput {
                library_id: lib_id.clone(),
                item_id: item.id.clone(),
                path: item.path.clone(),
                mtime: item.mtime,
            }])
            .await;
        assert_eq!(first.probed, 1);

        // Second run: mtime unchanged — freshness guard skips.
        let second = svc
            .probe_batch(&[ProbeInput {
                library_id: lib_id,
                item_id: item.id,
                path: item.path.clone(),
                mtime: item.mtime,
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

        // Recording subscriber: captures the final ProbeBatchProgress.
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

        // First run: probe succeeds.
        svc.probe_batch(&[ProbeInput {
            library_id: lib_id.clone(),
            item_id: item.id.clone(),
            path: item.path.clone(),
            mtime: item.mtime,
        }])
        .await;

        // Sleep so the new mtime is unambiguously later than the probe row.
        tokio::time::sleep(Duration::from_secs(2)).await;

        // Touch the file and bump the DB mtime so the probe row is stale.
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

        // Second run: stale — ffprobe re-runs.
        let second = svc
            .probe_batch(&[ProbeInput {
                library_id: lib_id,
                item_id: item.id,
                path: item.path,
                mtime: new_mtime,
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
            .with_runner(Arc::new(FailingProbeRunner));
        let report = svc
            .probe_batch(&[ProbeInput {
                library_id: lib_id,
                item_id: item.id.clone(),
                path: item.path.clone(),
                mtime: item.mtime,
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

        let stored = models::technical_info::find_optional_by_media_item_id(&pool, item.id)
            .await
            .expect("query");
        assert!(stored.is_none(), "failed probe must not write a row");
    }

    #[tokio::test]
    async fn batch_mixed_outcomes_are_counted_correctly() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let dir = TempDir::new().expect("temp dir");

        // Item A: will be probed (no prior data).
        let (lib_a, item_a) = setup_item(&handle, &dir, "a.mkv").await;

        // Item B: probe it once so it's fresh, then include it.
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
        }])
        .await;

        // Item C: will fail (use FailingProbeRunner).
        let (lib_c, item_c) = setup_item(&handle, &dir, "c.mkv").await;
        let failing_svc = ProbeService::new_for_test(pool.clone(), 1, handle)
            .await
            .with_runner(Arc::new(FailingProbeRunner));

        // Probe A + B with the real runner.
        let report_ab = svc
            .probe_batch(&[
                ProbeInput {
                    library_id: lib_a,
                    item_id: item_a.id,
                    path: item_a.path.clone(),
                    mtime: item_a.mtime,
                },
                ProbeInput {
                    library_id: lib_b,
                    item_id: item_b.id,
                    path: item_b.path,
                    mtime: item_b.mtime,
                },
            ])
            .await;
        assert_eq!(report_ab.probed, 1, "A probed, B fresh");
        assert_eq!(report_ab.already_fresh, 1);
        assert_eq!(report_ab.failed, 0);

        // Probe C with the failing runner.
        let report_c = failing_svc
            .probe_batch(&[ProbeInput {
                library_id: lib_c,
                item_id: item_c.id.clone(),
                path: item_c.path.clone(),
                mtime: item_c.mtime,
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

        // Create 4 items — each probe sleeps 100ms.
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
            });
        }

        // Serial: concurrency 1, 4 × 100ms ≈ 400ms.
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

        // Parallel: concurrency 4, 1 × 100ms ≈ 100ms.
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

    /// Wire the real `probe` descriptor into a started queue; every service
    /// clone shares the queue slot.
    async fn with_queue(
        db: &crate::test_support::TestDb,
        svc: ProbeService,
    ) -> (ProbeService, crate::services::QueueService) {
        let queue = crate::services::ops::jobs::start_test_queue(
            vec![crate::services::ops::jobs::scheduler::probe_job(
                svc.clone(),
            )],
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

    /// A tracked run completes: the libraries row lands on 'done' with the
    /// final probe counters (success path).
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

        // The orchestrator's exact sequence: note_run_started → 'running'
        // write (with the enqueue-snapshot item total) → enqueue.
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
        svc.enqueue_probes(vec![ProbeInput {
            library_id: lib_id.clone(),
            item_id: item.id.clone(),
            path: item.path.clone(),
            mtime: item.mtime,
        }])
        .await;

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
        }])
        .await;

        let id = wait_job_status(&queue, JOB_KIND, crate::JobStatus::Failed).await;
        queue.retry(&id, None, true).await.expect("retry");
        wait_job_status(&queue, JOB_KIND, crate::JobStatus::Succeeded).await;
        let stored = models::technical_info::find_optional_by_media_item_id(&pool, item.id)
            .await
            .expect("query");
        assert!(stored.is_some(), "the retried probe must store the row");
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
                // The service hands the runner its job token; honour it so a
                // cancel unwinds instead of burning the shutdown grace.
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

        // Simulate a process that died mid-probe: insert the queue row and
        // claim it (status running) before the queue starts.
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
        // The row can be written before the queue finalizes the job status;
        // poll for the terminal status rather than assuming the two are
        // synchronous.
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
}
