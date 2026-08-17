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

use crate::domain::{ItemId, LibraryId};
use crate::events::{EventBus, ProbeBatchProgress};
use crate::models;
use crate::probe::{FfprobeRunner, ProbeRunner};
use crate::services::trickplay::{TrickplayTask, TrickplayWorkerPool};
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WriteCommand};
use futures_util::FutureExt;
use sqlx::SqlitePool;
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::sync::{oneshot, Semaphore};
use tokio::time::timeout;

struct ProbeCounters {
    total_processed: AtomicU64,
    enqueued_total: AtomicU64,
    probed: AtomicU64,
    already_fresh: AtomicU64,
    failed: AtomicU64,
    generation: AtomicU64,
    /// Whether the current run has been stamped 'running' (via
    /// [`ProbeWorkerPool::note_run_started`]) and awaits finalization.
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
// Background worker pool
// ---------------------------------------------------------------------------

/// A task for one item to the probe pool.
#[derive(Debug, Clone)]
pub struct ProbeTask {
    pub library_id: LibraryId,
    pub item_id: ItemId,
    pub path: String,
    pub mtime: i64,
    /// Scan generation — set by [`ProbeWorkerPool::enqueue`].
    pub generation: u64,
}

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
    let _ = write_actor.send_low(WriteCommand::GenericUpdate {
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
    });
    if let Ok(Err(e)) = rx.await {
        tracing::error!(library_id = %lid, error = %e, "probe completion status write failed");
    }
}

/// Background worker pool for technical probing.
///
/// Accepts tasks via [`enqueue`](ProbeWorkerPool::enqueue) and processes
/// each item with ffprobe. Publishes [`ProbeBatchProgress`] events for SSE.
/// Workers exit when the pool is dropped.
#[derive(Clone)]
pub struct ProbeWorkerPool {
    tx: mpsc::Sender<ProbeTask>,
    /// Worker count recorded at spawn — `0` means "no workers, never busy".
    max_concurrent: usize,
    counters: Arc<Mutex<HashMap<LibraryId, Arc<ProbeCounters>>>>,
}

impl ProbeWorkerPool {
    /// Enqueue a batch of probe tasks. Stamps each task with the pool's
    /// current scan generation.
    ///
    /// The channel is **bounded** (`4× max_concurrent`): when workers are
    /// saturated, `send().await` applies backpressure to the enqueuer instead
    /// of letting the queue grow without bound on a huge first scan.
    pub async fn enqueue(&self, tasks: Vec<ProbeTask>) {
        if tasks.is_empty() {
            return;
        }
        let lid = tasks[0].library_id.clone();
        let c = probe_counters_for(&self.counters, &lid);
        let gen = c.generation.load(Ordering::Relaxed);
        let count = tasks.len() as u64;
        c.enqueued_total.fetch_add(count, Ordering::Relaxed);
        for (i, mut task) in tasks.into_iter().enumerate() {
            task.generation = gen;
            if self.tx.send(task).await.is_err() {
                tracing::warn!(
                    "probe pool channel closed — {} of {} tasks could not be enqueued",
                    i,
                    count
                );
                break;
            }
        }
    }

    /// Begin a tracked run: reset the per-library counters and mark the run
    /// active. **Owns the reset** — callers must not also call
    /// [`reset_counters`](Self::reset_counters). Called by the orchestrator
    /// when it writes `probe_status = 'running'`.
    pub fn note_run_started(&self, library_id: &LibraryId) {
        let c = probe_counters_for(&self.counters, library_id);
        c.reset();
        c.run_active.store(true, Ordering::Relaxed);
    }

    /// True while a tracked run is active and workers exist to drain it. The
    /// busy gate for re-scan rejection (Step 6).
    pub fn active(&self, library_id: &LibraryId) -> bool {
        if self.max_concurrent == 0 {
            return false; // no workers — never "busy"
        }
        self.counters
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(library_id)
            .is_some_and(|c| c.run_active.load(Ordering::Relaxed))
    }

    /// Whether the pool has at least one worker.
    pub fn has_workers(&self) -> bool {
        self.max_concurrent > 0
    }

    pub fn reset_counters(&self, library_id: &LibraryId) {
        probe_counters_for(&self.counters, library_id).reset();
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
    /// Optional trickplay pool — after a successful probe, the item is
    /// enqueued for sprite generation.
    trickplay_pool: Option<TrickplayWorkerPool>,
    /// WriteActor handle — all probe writes go through the actor.
    write_actor: WriteActorHandle,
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
            trickplay_pool: None,
            write_actor,
        }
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

    /// Attach a trickplay worker pool. After a successful probe, the item
    /// is enqueued for sprite generation — removing the timing race between
    /// parallel pools.
    pub fn with_trickplay_pool(mut self, pool: TrickplayWorkerPool) -> Self {
        self.trickplay_pool = Some(pool);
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
        probe_one(
            &self.pool,
            self.runner.as_ref(),
            input,
            self.per_probe_timeout,
            &self.write_actor,
        )
        .await
    }

    /// Spawn a background worker pool that processes probe tasks.
    ///
    /// The pool lives until dropped. Workers pull from a bounded channel
    /// (`4× max_concurrent` — enqueue backpressures once workers are
    /// saturated), acquire semaphore permits to bound concurrency, and call
    /// [`probe_single`](Self::probe_single) per task. Publishes
    /// [`ProbeBatchProgress`] events for SSE.
    ///
    /// Consumes `self` — the caller should clone the service first if it
    /// needs a handle for the batch API.
    pub fn spawn_pool(self) -> ProbeWorkerPool {
        // Bounded: 4× the worker count keeps workers fed without buffering a
        // huge first scan's entire task set in memory.
        let capacity = (4 * self.max_concurrent).max(1);
        let (tx, rx) = mpsc::channel::<ProbeTask>(capacity);
        let rx = Arc::new(tokio::sync::Mutex::new(rx));

        let counters: Arc<Mutex<HashMap<LibraryId, Arc<ProbeCounters>>>> =
            Arc::new(Mutex::new(HashMap::new()));

        let events = self.events.clone();
        let sem = Arc::new(Semaphore::new(self.max_concurrent));
        let max_concurrent = self.max_concurrent;

        if max_concurrent == 0 {
            tracing::warn!(
                "probe pool spawned with max_concurrent=0 — no workers will process tasks"
            );
        }

        for _ in 0..max_concurrent {
            let svc = self.clone();
            let rx = Arc::clone(&rx);
            let counters = Arc::clone(&counters);
            let events = events.clone();
            let sem = Arc::clone(&sem);
            // Cloned for the panic path — a panicked final task must still be
            // able to write the completion status (Step 4).
            let write_actor = self.write_actor.clone();

            tokio::spawn(async move {
                loop {
                    let task = {
                        let mut rx = rx.lock().await;
                        rx.recv().await
                    };
                    let task = match task {
                        Some(t) => t,
                        None => break,
                    };

                    let c = probe_counters_for(&counters, &task.library_id);
                    let cur_gen = c.generation.load(Ordering::Relaxed);
                    if task.generation != cur_gen {
                        continue;
                    }

                    let _permit = match sem.acquire().await {
                        Ok(p) => p,
                        Err(_) => break,
                    };

                    let svc = svc.clone();
                    let events = events.clone();
                    let counters = Arc::clone(&counters);
                    let lid = task.library_id.clone();
                    let write_actor = write_actor.clone();

                    let outcome = std::panic::AssertUnwindSafe(async {
                        let result = svc
                            .probe_single(&ProbeInput {
                                library_id: task.library_id.clone(),
                                item_id: task.item_id.clone(),
                                path: task.path.clone(),
                                mtime: task.mtime,
                            })
                            .await;

                        let c = probe_counters_for(&counters, &lid);

                        match result {
                            ProbeOutcome::Probed => {
                                c.probed.fetch_add(1, Ordering::Relaxed);
                                if let Some(ref tp) = svc.trickplay_pool {
                                    tp.enqueue(vec![TrickplayTask {
                                        item_id: task.item_id.clone(),
                                        library_id: task.library_id.clone(),
                                        path: std::path::PathBuf::from(&task.path),
                                        mtime: task.mtime,
                                        generation: 0,
                                    }])
                                    .await;
                                }
                            }
                            ProbeOutcome::AlreadyFresh => {
                                c.already_fresh.fetch_add(1, Ordering::Relaxed);
                            }
                            ProbeOutcome::Failed(_) => {
                                c.failed.fetch_add(1, Ordering::Relaxed);
                            }
                        }

                        let prev = c.total_processed.fetch_add(1, Ordering::Relaxed);
                        let tp = prev + 1;
                        let total = c.enqueued_total.load(Ordering::Relaxed);

                        let interval = crate::util::progress_interval(tp);
                        if tp.is_multiple_of(interval) || tp >= total {
                            if let Some(bus) = &events {
                                bus.publish(&ProbeBatchProgress {
                                    library_id: lid.clone(),
                                    done: tp,
                                    total,
                                    probed: c.probed.load(Ordering::Relaxed),
                                    already_fresh: c.already_fresh.load(Ordering::Relaxed),
                                    failed: c.failed.load(Ordering::Relaxed),
                                })
                                .await;
                            }
                        }

                        probe_maybe_finalize(&counters, &lid, &write_actor).await;
                    })
                    .catch_unwind()
                    .await;

                    if let Err(panic) = outcome {
                        let c = probe_counters_for(&counters, &lid);
                        c.failed.fetch_add(1, Ordering::Relaxed);
                        c.total_processed.fetch_add(1, Ordering::Relaxed);
                        let msg = panic
                            .downcast_ref::<&str>()
                            .map(|s| s.to_string())
                            .or_else(|| panic.downcast_ref::<String>().cloned())
                            .unwrap_or_else(|| "unknown panic".to_owned());
                        tracing::error!(
                            item_id = %task.item_id,
                            path = %task.path,
                            panic = %msg,
                            "probe pool worker: task panicked — continuing"
                        );
                        probe_maybe_finalize(&counters, &lid, &write_actor).await;
                    }
                }
            });
        }

        ProbeWorkerPool {
            tx,
            max_concurrent,
            counters,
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
            let input = input.clone();

            handles.push(tokio::spawn(async move {
                let _permit = sem.acquire().await;
                probe_one(&pool, runner.as_ref(), &input, timeout_dur, &write_actor).await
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
            if (done as u64).is_multiple_of(interval) || done == items.len() {
                if let Some(bus) = &self.events {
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
}

/// Probe a single file, respecting the freshness check and per-probe timeout.
async fn probe_one(
    pool: &SqlitePool,
    runner: &dyn ProbeRunner,
    input: &ProbeInput,
    per_timeout: Duration,
    write_actor: &WriteActorHandle,
) -> ProbeOutcome {
    // Freshness guard — skip if the stored probe row is newer than the file's
    // mtime, meaning the file hasn't changed since it was last probed.
    if let Ok(Some(existing)) =
        models::technical_info::find_optional_by_media_item_id(pool, input.item_id.clone()).await
    {
        if input.mtime <= existing.updated_at {
            return ProbeOutcome::AlreadyFresh;
        }
    }

    let probe_result = timeout(per_timeout, runner.probe(Path::new(&input.path))).await;

    match probe_result {
        Ok(Ok(probed)) => {
            let (tx, rx) = oneshot::channel();
            if write_actor
                .send_low(WriteCommand::ProbeItem {
                    item_id: input.item_id.clone(),
                    library_id: input.library_id.clone(),
                    probed: Box::new(probed),
                    reply: tx,
                })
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
        Ok(Err(e)) => ProbeOutcome::Failed(ProbeFailure {
            item_id: input.item_id.clone(),
            path: input.path.clone(),
            reason: e.to_string(),
        }),
        Err(_elapsed) => ProbeOutcome::Failed(ProbeFailure {
            item_id: input.item_id.clone(),
            path: input.path.clone(),
            reason: "probe timed out after 30s".into(),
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
    ) -> Result<crate::probe::ProbedTechnicalInfo, crate::probe::ProbeError> {
        use std::sync::atomic::Ordering;
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(crate::probe::ProbedTechnicalInfo {
            container: Some("matroska,webm".into()),
            video_codec: Some("h264".into()),
            audio_codec: Some("aac".into()),
            resolution_width: Some(1920),
            resolution_height: Some(1080),
            duration_seconds: Some(5400.0),
            audio_tracks: vec![crate::probe::ProbedAudioTrack {
                track_index: 1,
                codec: Some("aac".into()),
                language: Some("ara".into()),
                channels: Some(2),
            }],
            subtitle_tracks: vec![],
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
    ) -> Result<crate::probe::ProbedTechnicalInfo, crate::probe::ProbeError> {
        Err(crate::probe::ProbeError::FfprobeNotFound("ffprobe".into()))
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    use crate::models::media_item;
    use crate::models::LibraryType;
    use crate::models::{library, PipelineStatus};
    use crate::probe::{ProbeError, ProbedTechnicalInfo};
    use crate::test_support;
    use std::sync::atomic::AtomicUsize;
    use tempfile::TempDir;

    // ---- helpers ----

    async fn setup_item(
        handle: &crate::write_actor::WriteActorHandle,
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
                    duration_seconds: None,
                    audio_tracks: vec![],
                    subtitle_tracks: vec![],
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

    /// A tracked pool run completes: the libraries row lands on 'done' with
    /// the final probe counters (success path).
    #[tokio::test]
    async fn pool_stamps_probe_done_after_run() {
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
        let worker_pool = svc.spawn_pool();

        // The orchestrator's exact sequence: note_run_started → 'running'
        // write (with the enqueue-snapshot item total) → enqueue.
        worker_pool.note_run_started(&lib_id);
        handle
            .update(
                crate::write_actor::WritePriority::Low,
                crate::write_actor::TableName::Libraries,
                vec!["probe_status", "probe_total"],
                vec![
                    crate::write_actor::SqlValue::text("running"),
                    crate::write_actor::SqlValue::integer(1),
                ],
                vec!["id"],
                vec![crate::write_actor::SqlValue::text(lib_id.as_str())],
            )
            .await
            .expect("stamp running");
        worker_pool
            .enqueue(vec![ProbeTask {
                library_id: lib_id.clone(),
                item_id: item.id.clone(),
                path: item.path.clone(),
                mtime: item.mtime,
                generation: 0,
            }])
            .await;

        // Poll until the run finalizes.
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            let stored = library::find_by_id(&pool, lib_id.clone())
                .await
                .expect("find library");
            if stored.probe_status == PipelineStatus::Done {
                break;
            }
            if tokio::time::Instant::now() > deadline {
                panic!("probe_status never reached done");
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }

        let stored = library::find_by_id(&pool, lib_id.clone())
            .await
            .expect("find");
        assert_eq!(stored.probe_status, PipelineStatus::Done);
        assert_eq!(stored.probe_done, 1);
        assert_eq!(stored.probe_total, 1);
        assert_eq!(stored.probe_failed, 0);
        assert!(!worker_pool.active(&lib_id), "run finalized → not busy");
    }
}
