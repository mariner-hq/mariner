//! Metadata enrichment service — turns freshly-scanned media items into
//! fully-populated ones by querying providers for metadata (genres, cast,
//! crew, seasons, artist/album linkage).
//!
//! Technical probing is handled by the standalone [`super::probe::ProbeService`]
//! and its [`ProbeWorkerPool`] — independent of enrichment.
//!
//! This is wired as a distinct operation — not auto-chained to scanning.

use crate::events::{BulkEnrichmentProgress, EventBus, ItemMetadataUpdated};
use crate::{ItemId, LibraryId, MediaMetadataId, ShowId};
use mariner_db::models::media_item::{self, MediaItem};
use mariner_db::models::media_metadata;
#[cfg(test)]
use mariner_db::models::media_metadata::UpsertMetadata;
#[cfg(test)]
use mariner_db::models::{genre, person};
use mariner_db::models::{tv_season, tv_show, LibraryType, ModelError};
use mariner_naming as filename_parser;
use mariner_providers::gateway::Gateway;
use mariner_providers::{
    GatewayError, NfoError, ProviderError, ProviderMetadata, ProviderSearchResult,
};
use mariner_types::ParsedFilename;
// Tests reference items via `models::Foo`.
use crate::parental::ContentRestriction;
use crate::services::parental::assert_item_viewable;
use crate::services::ImageService;
use futures_util::FutureExt;
#[cfg(test)]
use mariner_db::models;
use mariner_db::write_actor::{
    EnrichItemFullResult, EnrichShowFullResult, SqlValue, TableName, WriteActorHandle,
    WriteCommand, WritePriority,
};
use sqlx::SqlitePool;
use std::collections::HashMap;
use std::path::Path;
use std::str::FromStr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use thiserror::Error;
use tokio::sync::{mpsc, oneshot};

// ---------------------------------------------------------------------------
// Per-library counters
// ---------------------------------------------------------------------------

struct EnrichmentCounters {
    total_processed: AtomicU64,
    enqueued_total: AtomicU64,
    enriched: AtomicU64,
    failed: AtomicU64,
    generation: AtomicU64,
    /// Show tasks still in flight for this library — the status must not flip
    /// to 'done' while shows are running (show tasks are deliberately excluded
    /// from the item-only progress counters).
    pending_shows: AtomicU64,
    /// Episodes written by show-first runs (D7) — surfaced on the progress
    /// event so a TV-only run reports meaningful episode progress.
    episodes_written: AtomicU64,
    /// Shows successfully enriched (Issue 4 — show outcomes were previously
    /// invisible in the item counters).
    shows_done: AtomicU64,
    /// Shows whose enrichment failed or timed out (Issue 4).
    shows_failed: AtomicU64,
    /// Whether the current run has been stamped 'running' (via
    /// [`EnrichmentWorkerPool::note_run_started`]) and awaits finalization.
    run_active: AtomicBool,
    /// std::sync::Mutex — held for microseconds. `unwrap_or_else`
    /// recovers the guard even if poisoned (panics in critical sections
    /// don't happen and wouldn't corrupt the data if they did).
    failed_paths: Mutex<Vec<String>>,
}

impl Default for EnrichmentCounters {
    fn default() -> Self {
        Self {
            total_processed: AtomicU64::new(0),
            enqueued_total: AtomicU64::new(0),
            enriched: AtomicU64::new(0),
            failed: AtomicU64::new(0),
            generation: AtomicU64::new(0),
            pending_shows: AtomicU64::new(0),
            episodes_written: AtomicU64::new(0),
            shows_done: AtomicU64::new(0),
            shows_failed: AtomicU64::new(0),
            run_active: AtomicBool::new(false),
            failed_paths: Mutex::new(Vec::new()),
        }
    }
}

impl EnrichmentCounters {
    fn reset(&self) {
        self.total_processed.store(0, Ordering::Relaxed);
        self.enqueued_total.store(0, Ordering::Relaxed);
        self.enriched.store(0, Ordering::Relaxed);
        self.failed.store(0, Ordering::Relaxed);
        self.pending_shows.store(0, Ordering::Relaxed);
        self.episodes_written.store(0, Ordering::Relaxed);
        self.run_active.store(false, Ordering::Relaxed);
        self.generation.fetch_add(1, Ordering::Relaxed);
        self.failed_paths
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
    }
}

fn enrichment_counters_for(
    map: &std::sync::Mutex<HashMap<LibraryId, Arc<EnrichmentCounters>>>,
    id: &LibraryId,
) -> Arc<EnrichmentCounters> {
    let mut m = map.lock().unwrap_or_else(|e| e.into_inner());
    m.entry(id.clone())
        .or_insert_with(|| Arc::new(EnrichmentCounters::default()))
        .clone()
}

// ---------------------------------------------------------------------------
// Error type
// ---------------------------------------------------------------------------

/// Errors specific to the enrichment pipeline.
#[derive(Error, Debug)]
pub enum EnrichmentError {
    /// A repository/domain-model error.
    #[error(transparent)]
    Repository(#[from] ModelError),

    /// A provider-level error during search or fetch.
    #[error(transparent)]
    Provider(#[from] ProviderError),

    /// A gateway-level error (no match provider configured, all exhausted).
    #[error(transparent)]
    Gateway(#[from] GatewayError),

    /// NFO import failed.
    #[error(transparent)]
    Nfo(#[from] NfoError),

    /// The filename could not be parsed into a searchable query.
    #[error("cannot parse filename: {0}")]
    UnparseableFilename(String),

    /// No provider is configured for this library type.
    #[error("no provider configured for library type: {0:?}")]
    NoProviderConfigured(LibraryType),
}

// ---------------------------------------------------------------------------
// Report types
// ---------------------------------------------------------------------------

/// Summary of a bulk enrichment run.
#[derive(Debug, Clone, serde::Serialize)]
pub struct EnrichmentReport {
    /// Total items processed.
    pub items_processed: usize,
    /// Items successfully enriched (metadata written).
    pub items_enriched: usize,
    /// Items skipped (already enriched without needs_review).
    pub items_skipped: usize,
    /// Items that failed enrichment.
    pub items_failed: usize,
    /// Per-item failure details.
    pub failures: Vec<EnrichmentFailure>,
}

/// Details about a single enrichment failure.
#[derive(Debug, Clone, serde::Serialize)]
pub struct EnrichmentFailure {
    /// The media item that failed.
    pub item_id: ItemId,
    /// The item's filesystem path.
    pub path: String,
    /// Human-readable reason for the failure.
    pub reason: String,
}

// ---------------------------------------------------------------------------
// Rate-limiting queue
// ---------------------------------------------------------------------------

/// A simple rate-limiting queue that serialises enrichment calls.
///
/// Uses a `tokio::sync::Semaphore` to limit concurrent executions.
/// Default concurrency is 1 (fully serial) — safe for not hammering
/// any single provider. Bump via `new(n)` when confidence in correctness
/// is established.
pub struct EnrichmentQueue {
    semaphore: tokio::sync::Semaphore,
}

/// Cap on the incomplete-episode paths the show apply endpoint returns in one
/// response (a show with hundreds of gaps reports the first page plus the
/// true count).
const APPLY_GAPS_PATH_LIMIT: i64 = 20;

impl EnrichmentQueue {
    /// Create a queue with the given maximum concurrency.
    pub fn new(max_concurrent: usize) -> Self {
        Self {
            semaphore: tokio::sync::Semaphore::new(max_concurrent),
        }
    }

    /// Acquire a slot, run `f`, release the slot.
    pub async fn run<T, F, Fut>(&self, f: F) -> Result<T, EnrichmentError>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = Result<T, EnrichmentError>>,
    {
        let _permit = self.semaphore.acquire().await.map_err(|_| {
            EnrichmentError::Provider(ProviderError::ProviderFailure(
                "enrichment queue semaphore closed".into(),
            ))
        })?;
        f().await
    }
}

// ---------------------------------------------------------------------------
// Background worker pool
// ---------------------------------------------------------------------------

/// A task for the enrichment pool — either an item or a TV show.
#[derive(Debug, Clone)]
pub enum EnrichmentTask {
    /// Enrich a single media item (movie, episode, track, …).
    Item {
        item_id: ItemId,
        library_id: LibraryId,
        path: String,
        mtime: i64,
        /// Scan generation — set by [`EnrichmentWorkerPool::enqueue`].
        /// Workers discard item tasks whose generation doesn't match the
        /// pool's current generation, preventing duplicate processing when
        /// a new scan starts while items from the previous scan are still
        /// queued.
        generation: u64,
    },
    /// Enrich a TV show (poster, overview, year) and its seasons (name).
    /// Not subject to scan-generation gating — always processed once
    /// enqueued (show enrichment has its own idempotency via the early-exit
    /// in [`EnrichmentService::enrich_show`]).
    Show {
        show_id: ShowId,
        library_id: LibraryId,
    },
}

/// Background worker pool for metadata enrichment.
///
/// Accepts tasks via [`enqueue`](EnrichmentWorkerPool::enqueue) and processes
/// each item's metadata (provider search + fetch + DB write). Publishes
/// [`BulkEnrichmentProgress`] events for SSE. Workers exit when the pool is
/// dropped.
#[derive(Clone)]
pub struct EnrichmentWorkerPool {
    tx: mpsc::Sender<EnrichmentTask>,
    /// Worker count recorded at spawn — `0` means "no workers, never busy"
    /// (the service can be configured with `max_concurrent = 0`).
    max_concurrent: usize,
    counters: Arc<Mutex<HashMap<LibraryId, Arc<EnrichmentCounters>>>>,
    /// Per-library start locks: serialize the "is a run active?" check + counter
    /// reset + first enqueue so two concurrent admin triggers on the same
    /// library can't clobber each other's run accounting.
    start_locks: Arc<Mutex<HashMap<LibraryId, Arc<tokio::sync::Mutex<()>>>>>,
}

/// Shared completion write for enrichment runs. Called after every item task,
/// every show task, and in both panic arms so a run can never get stuck at
/// 'running' with no workers left to finalize it.
///
/// Single-winner: only the worker that flips `run_active` true→false proceeds
/// (two workers finishing simultaneously both pass the item/show checks, but
/// the `compare_exchange` dedupes them to one write). The `WHERE` guard
/// (`status='running' AND enrichment_total=<run total>`) keeps the write
/// idempotent against any residual race.
async fn maybe_finalize(
    counters: &Arc<Mutex<HashMap<LibraryId, Arc<EnrichmentCounters>>>>,
    lid: &LibraryId,
    write_actor: &WriteActorHandle,
    events: &EventBus,
) {
    let c = enrichment_counters_for(counters, lid);
    if !c.run_active.load(Ordering::Relaxed) {
        return;
    }
    let items_done =
        c.total_processed.load(Ordering::Relaxed) >= c.enqueued_total.load(Ordering::Relaxed);
    // u64 — can never go negative; `== 0` means "no show tasks in flight".
    let shows_done = c.pending_shows.load(Ordering::Relaxed) == 0;
    if !(items_done && shows_done) {
        return;
    }
    if c.run_active
        .compare_exchange(true, false, Ordering::Relaxed, Ordering::Relaxed)
        .is_err()
    {
        return;
    }

    let (tx, rx) = tokio::sync::oneshot::channel();
    let _ = write_actor.send_low(WriteCommand::GenericUpdate {
        table: TableName::Libraries,
        set_columns: vec![
            "enrichment_status",
            "enrichment_done",
            "enrichment_total",
            "enrichment_failed",
            "enrichment_episodes_written",
        ],
        set_values: vec![
            SqlValue::text("done"),
            SqlValue::integer(c.total_processed.load(Ordering::Relaxed) as i64),
            SqlValue::integer(c.enqueued_total.load(Ordering::Relaxed) as i64),
            SqlValue::integer(c.failed.load(Ordering::Relaxed) as i64),
            SqlValue::integer(c.episodes_written.load(Ordering::Relaxed) as i64),
        ],
        // Defense-in-depth: only finalize the run whose total this row still
        // records (a newer scan's `running` write would carry a new total).
        filter_columns: vec!["id", "enrichment_status", "enrichment_total"],
        filter_values: vec![
            SqlValue::text(lid.as_str()),
            SqlValue::text("running"),
            SqlValue::integer(c.enqueued_total.load(Ordering::Relaxed) as i64),
        ],
        reply: tx,
    });
    if let Ok(Err(e)) = rx.await {
        tracing::error!(library_id = %lid, error = %e, "enrichment completion status write failed");
    }

    // Terminal SSE tick: after the 'done' write lands, publish ONE final
    // progress event carrying `run_complete = true` (and the accumulated
    // failure paths, matching the item-terminal-event pattern above). This is
    // the frontend's "the run is really over" signal — a show-first (TV) run
    // reports `done=0/total=0` on every tick, so without this marker the UI
    // could never tell the last tick from the first and would treat the run as
    // active forever.
    let failed_paths = c
        .failed_paths
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    events
        .publish(&BulkEnrichmentProgress {
            library_id: lid.clone(),
            done: c.total_processed.load(Ordering::Relaxed),
            total: c.enqueued_total.load(Ordering::Relaxed),
            enriched: c.enriched.load(Ordering::Relaxed),
            skipped: 0,
            failed: c.failed.load(Ordering::Relaxed),
            episodes_written: c.episodes_written.load(Ordering::Relaxed),
            shows_done: c.shows_done.load(Ordering::Relaxed),
            shows_failed: c.shows_failed.load(Ordering::Relaxed),
            failed_paths,
            run_complete: true,
        })
        .await;
}

/// Decrement the in-flight show counter (floored at 0). Called by the worker
/// loop after every show task completes — success, failure, or panic. The
/// increment lives in [`EnrichmentWorkerPool::enqueue`] (before the send
/// loop), so a worker can never decrement before its own increment lands.
fn note_show_finished_for(
    counters: &Arc<Mutex<HashMap<LibraryId, Arc<EnrichmentCounters>>>>,
    lid: &LibraryId,
) {
    let c = enrichment_counters_for(counters, lid);
    c.pending_shows
        .try_update(Ordering::Relaxed, Ordering::Relaxed, |v| {
            Some(v.saturating_sub(1))
        })
        .ok();
}

impl EnrichmentWorkerPool {
    /// Enqueue a batch of enrichment tasks. Non-blocking — returns immediately.
    /// Stamps each [`EnrichmentTask::Item`] with the pool's current scan
    /// generation so workers discard stale item tasks when a new scan starts
    /// mid-processing. Show tasks are never generation-gated.
    ///
    /// Only [`EnrichmentTask::Item`] tasks feed the item progress counters —
    /// show tasks still run, but must not inflate the item-level
    /// [`BulkEnrichmentProgress`] users see in the UI. Show tasks are
    /// accounted separately via `pending_shows`, incremented **before** the
    /// send loop so a worker can never decrement it before the increment
    /// lands (mirrors the existing `enqueued_total` pattern below).
    ///
    /// Returns `Err` when the channel is closed (all workers exited) so
    /// callers like `enqueue_show` can surface it; the orchestrator ignores
    /// the result with `let _ =`.
    ///
    /// The channel is **bounded** (`4× max_concurrent`): when workers are
    /// saturated, `send().await` applies backpressure to the enqueuer (the
    /// scan orchestrator) instead of letting the queue grow without bound on
    /// a huge first scan.
    pub async fn enqueue(&self, tasks: Vec<EnrichmentTask>) -> Result<(), EnrichmentError> {
        if tasks.is_empty() {
            return Ok(());
        }
        let lid = match &tasks[0] {
            EnrichmentTask::Item { library_id, .. } | EnrichmentTask::Show { library_id, .. } => {
                library_id.clone()
            }
        };
        let c = enrichment_counters_for(&self.counters, &lid);
        let gen = c.generation.load(Ordering::Relaxed);
        let count = tasks.len() as u64;
        let item_count = tasks
            .iter()
            .filter(|t| matches!(t, EnrichmentTask::Item { .. }))
            .count() as u64;
        let show_count = tasks
            .iter()
            .filter(|t| matches!(t, EnrichmentTask::Show { .. }))
            .count() as u64;
        c.enqueued_total.fetch_add(item_count, Ordering::Relaxed);
        c.pending_shows.fetch_add(show_count, Ordering::Relaxed);
        for (i, task) in tasks.into_iter().enumerate() {
            let task = match task {
                EnrichmentTask::Item {
                    item_id,
                    library_id,
                    path,
                    mtime,
                    ..
                } => EnrichmentTask::Item {
                    item_id,
                    library_id,
                    path,
                    mtime,
                    generation: gen,
                },
                show @ EnrichmentTask::Show { .. } => show,
            };
            if self.tx.send(task).await.is_err() {
                tracing::warn!(
                    "enrichment pool channel closed — {} of {} tasks could not be enqueued",
                    i,
                    count
                );
                return Err(EnrichmentError::Provider(ProviderError::ProviderFailure(
                    "enrichment pool channel closed".into(),
                )));
            }
        }
        Ok(())
    }

    /// Begin a tracked run: reset the per-library counters and mark the run
    /// active. **Owns the reset** — callers must not also call
    /// [`reset_counters`](Self::reset_counters) (that would double-bump the
    /// generation and discard freshly-stamped tasks). Called by the
    /// orchestrator when it writes `enrichment_status = 'running'`.
    pub fn note_run_started(&self, library_id: &LibraryId) {
        let c = enrichment_counters_for(&self.counters, library_id);
        c.reset();
        c.run_active.store(true, Ordering::Relaxed);
    }

    /// Abort a run that was started but could not be enqueued (e.g. the worker
    /// channel closed). Drops the active flag so the library is not left busy;
    /// the DB `running` stamp is reverted by the caller. Callers MUST hold the
    /// per-library [`start_lock`](Self::run_start_lock) while calling this.
    pub fn note_run_aborted(&self, library_id: &LibraryId) {
        let c = enrichment_counters_for(&self.counters, library_id);
        c.run_active.store(false, Ordering::Relaxed);
    }

    /// The per-library mutex that serializes run-start sequences (the
    /// `active()`-check → counter reset → first enqueue). Returns the same
    /// lock for a library on every call, so concurrent callers contend on it.
    pub fn run_start_lock(&self, library_id: &LibraryId) -> Arc<tokio::sync::Mutex<()>> {
        let mut map = self.start_locks.lock().unwrap_or_else(|e| e.into_inner());
        map.entry(library_id.clone())
            .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
            .clone()
    }

    /// The in-memory item total currently enqueued for a library's run. Used
    /// to keep the persisted `running` total aligned with the pool counter so
    /// [`maybe_finalize`]'s idempotency guard (`WHERE enrichment_total = ?`)
    /// matches once a run is finalized.
    pub fn enqueued_total(&self, library_id: &LibraryId) -> u64 {
        enrichment_counters_for(&self.counters, library_id)
            .enqueued_total
            .load(Ordering::Relaxed)
    }

    /// Show tasks still in flight for this library (see `pending_shows` on
    /// [`EnrichmentCounters`]). Read accessor for tests and observability —
    /// show tasks are excluded from the item counters, so this is the only
    /// count of a show-first run's outstanding work.
    pub fn pending_shows(&self, library_id: &LibraryId) -> u64 {
        enrichment_counters_for(&self.counters, library_id)
            .pending_shows
            .load(Ordering::Relaxed)
    }

    /// A show task finished (success, failure, or panic) — decrement
    /// `pending_shows` (floored at 0) and finalize if the run is done.
    pub fn note_show_finished(&self, library_id: &LibraryId) {
        note_show_finished_for(&self.counters, library_id);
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

    /// Whether the pool has at least one worker. `max_concurrent = 0` pools
    /// spawn no workers, so tasks never process — the orchestrator must not
    /// stamp 'running' for them.
    pub fn has_workers(&self) -> bool {
        self.max_concurrent > 0
    }

    /// Reset per-library counters and bump the scan generation. Called by
    /// the orchestrator before enqueuing items for a new scan. Prefer
    /// [`note_run_started`](Self::note_run_started) for scan-triggered runs —
    /// it also marks the run active so completion is written.
    pub fn reset_counters(&self, library_id: &LibraryId) {
        enrichment_counters_for(&self.counters, library_id).reset();
    }
}

/// An owner whose artwork the enrichment prefetch warms (ADR-068).
#[derive(Clone)]
enum ImagePrefetchOwner {
    Item(ItemId),
    Show(ShowId),
}

impl std::fmt::Display for ImagePrefetchOwner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ImagePrefetchOwner::Item(id) => write!(f, "item:{id}"),
            ImagePrefetchOwner::Show(id) => write!(f, "show:{id}"),
        }
    }
}

// ---------------------------------------------------------------------------
// EnrichmentService
// ---------------------------------------------------------------------------

/// Metadata enrichment capability — turns a freshly-scanned, metadata-less
/// media_item into a fully populated one.
///
/// Owns the database pool, the provider gateway, and the rate-limiting queue.
/// For batch enrichment in production, use [`EnrichmentWorkerPool`] via
/// [`spawn_pool`](Self::spawn_pool); the synchronous
/// [`enrich_library`](Self::enrich_library) method is a convenience for tests.
#[derive(Clone)]
pub struct EnrichmentService {
    pool: SqlitePool,

    gateway: Gateway,

    queue: Arc<EnrichmentQueue>,
    events: EventBus,
    per_item_timeout: Duration,
    /// Maximum concurrent enrichment operations for the worker pool.
    pub max_concurrent: usize,
    /// The spawned worker pool — populated by [`spawn_pool`]. API handlers use
    /// this to enqueue on-demand show enrichment **through the same route as
    /// everything else** (`enqueue`), so `pending_shows` accounting stays
    /// symmetric regardless of task origin (invariant: every task submission
    /// goes through `EnrichmentWorkerPool::enqueue`).
    worker_pool: Arc<Mutex<Option<EnrichmentWorkerPool>>>,
    /// WriteActor handle — all enrichment writes go through the actor.
    write_actor: WriteActorHandle,
    /// Local artwork cache (ADR-068) — when present, freshly enriched items
    /// prefetch their poster/backdrop so first render is offline-safe.
    /// Lenient: a slow/failed fetch never delays enrichment (the proxy route
    /// fills the cache lazily anyway).
    image_prefetch: Option<ImageService>,
}

impl EnrichmentService {
    pub fn new(
        pool: SqlitePool,
        gateway: Gateway,
        events: EventBus,
        write_actor: WriteActorHandle,
    ) -> Self {
        Self {
            pool,
            gateway,
            queue: Arc::new(EnrichmentQueue::new(1)),
            events,
            per_item_timeout: Duration::from_secs(120),
            max_concurrent: 1,
            worker_pool: Arc::new(Mutex::new(None)),
            write_actor,
            image_prefetch: None,
        }
    }

    /// The underlying DB pool — lets API handlers run repo queries (e.g. the
    /// apply endpoint's remaining-gaps check) against the same pool the
    /// enrichment writes go through.
    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    /// Remaining metadata gaps for a show after a manual apply — what
    /// the metadata-apply endpoint reports, so the admin learns what the show
    /// still needs instead of re-checking the health page. Delegates to the
    /// tv_show repo health query (paths capped at
    /// [`APPLY_GAPS_PATH_LIMIT`]).
    pub async fn show_remaining_gaps(
        &self,
        show_id: &ShowId,
    ) -> Result<mariner_db::models::tv_show::ShowMetadataGaps, EnrichmentError> {
        mariner_db::models::tv_show::show_metadata_gaps(&self.pool, show_id, APPLY_GAPS_PATH_LIMIT)
            .await
            .map_err(EnrichmentError::Repository)
    }

    /// Attach the local artwork cache for post-enrichment prefetch (ADR-068).
    pub fn with_image_prefetch(mut self, service: ImageService) -> Self {
        self.image_prefetch = Some(service);
        self
    }

    /// Best-effort prefetch of an owner's poster + backdrop into the image
    /// cache — fire-and-forget, bounded by the image service's own semaphore.
    /// Failures are logged, never propagated.
    fn spawn_image_prefetch(&self, owner: ImagePrefetchOwner) {
        let Some(images) = self.image_prefetch.clone() else {
            return;
        };
        tokio::spawn(async move {
            for kind in ["poster", "backdrop"] {
                let result = match &owner {
                    ImagePrefetchOwner::Item(id) => images.resolve_item(id, kind).await,
                    ImagePrefetchOwner::Show(id) => images.resolve_show(id, kind).await,
                };
                if let Err(e) = result {
                    tracing::debug!(owner = %owner, kind, error = %e, "image prefetch skipped");
                }
            }
        });
    }

    #[cfg(any(test, feature = "test-utils"))]
    pub async fn new_for_test(
        pool: SqlitePool,
        gateway: Gateway,
        events: EventBus,
        write_actor: WriteActorHandle,
    ) -> Self {
        Self::new(pool, gateway, events, write_actor)
    }

    /// Override the per-item enrichment timeout (default: 120s).
    pub fn with_per_item_timeout(mut self, secs: u64) -> Self {
        self.per_item_timeout = Duration::from_secs(secs);
        self
    }

    /// Override the enrichment queue concurrency (default: 1).
    pub fn with_max_concurrent(mut self, max_concurrent: usize) -> Self {
        self.queue = Arc::new(EnrichmentQueue::new(max_concurrent));
        self.max_concurrent = max_concurrent;
        self
    }

    /// Spawn a background worker pool that processes enrichment tasks.
    ///
    /// The pool lives until dropped. Workers pull from a bounded channel
    /// (`4× max_concurrent` — enqueue backpressures once workers are
    /// saturated, bounding memory on huge first scans), acquire semaphore
    /// permits to bound concurrency, and process each item's
    /// metadata (provider search + fetch + DB write). Publishes
    /// [`BulkEnrichmentProgress`] events for SSE every 10 items.
    ///
    /// Spawn background workers that process tasks from the pool's internal
    /// channel. Returns a handle the orchestrator uses to enqueue batches.
    ///
    /// Stores a clone of the pool on `self` so API handlers can enqueue
    /// on-demand show enrichment through the same `enqueue` route as scans
    /// (accounting invariant — no direct channel sends).
    pub fn spawn_pool(&self) -> EnrichmentWorkerPool {
        {
            let pool_guard = self.worker_pool.lock().unwrap_or_else(|e| e.into_inner());
            assert!(
                pool_guard.is_none(),
                "spawn_pool called twice on the same EnrichmentService — \
                 each service clone produces exactly one pool; \
                 clone the service first if you need a second pool"
            );
        }

        // Bounded: 4× the worker count is enough to keep workers fed without
        // letting a 100k-item first scan buffer the whole set in memory.
        let capacity = (4 * self.max_concurrent).max(1);
        let (tx, rx) = mpsc::channel::<EnrichmentTask>(capacity);
        let rx = Arc::new(tokio::sync::Mutex::new(rx));

        let counters: Arc<Mutex<HashMap<LibraryId, Arc<EnrichmentCounters>>>> =
            Arc::new(Mutex::new(HashMap::new()));

        let start_locks: Arc<Mutex<HashMap<LibraryId, Arc<tokio::sync::Mutex<()>>>>> =
            Arc::new(Mutex::new(HashMap::new()));

        let events = self.events.clone();
        let sem = Arc::new(tokio::sync::Semaphore::new(self.max_concurrent));
        let max_concurrent = self.max_concurrent;

        if max_concurrent == 0 {
            tracing::warn!(
                "enrichment pool spawned with max_concurrent=0 — no workers will process tasks"
            );
        }

        // Build the handle before spawning so `enqueue_show` can route through
        // it immediately, and so `max_concurrent` (needed by `active()`/the
        // busy gate) is recorded on the pool.
        let pool = EnrichmentWorkerPool {
            tx: tx.clone(),
            max_concurrent,
            counters: Arc::clone(&counters),
            start_locks,
        };
        *self.worker_pool.lock().unwrap_or_else(|e| e.into_inner()) = Some(pool.clone());

        for _ in 0..max_concurrent {
            let svc = self.clone();
            let rx = Arc::clone(&rx);
            let counters = Arc::clone(&counters);
            let events = events.clone();
            let sem = Arc::clone(&sem);
            // Cloned for the panic paths — a panicked final task must still be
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

                    let (lid, generation) = match &task {
                        EnrichmentTask::Item {
                            library_id,
                            generation,
                            ..
                        } => (library_id.clone(), *generation),
                        EnrichmentTask::Show { library_id, .. } => (library_id.clone(), 0),
                    };

                    // Item tasks are generation-gated to discard stale
                    // tasks from a previous scan. Show tasks are never
                    // gated — they have their own idempotency via the
                    // early-exit in `enrich_show`.
                    if matches!(task, EnrichmentTask::Item { .. }) {
                        let c = enrichment_counters_for(&counters, &lid);
                        let cur_gen = c.generation.load(Ordering::Relaxed);
                        if generation != cur_gen {
                            continue;
                        }
                    }

                    let _permit = match sem.acquire().await {
                        Ok(p) => p,
                        Err(_) => break,
                    };

                    let svc = svc.clone();
                    let events = events.clone();
                    let counters = Arc::clone(&counters);
                    let lid2 = lid.clone();
                    let write_actor = write_actor.clone();

                    let outcome = std::panic::AssertUnwindSafe(async {
                        match &task {
                            EnrichmentTask::Item { item_id, path, .. } => {
                                let enrich_result = tokio::time::timeout(
                                    svc.per_item_timeout,
                                    svc.enrich_item_or_full(item_id.clone()),
                                )
                                .await;

                                let c = enrichment_counters_for(&counters, &lid2);

                                match enrich_result {
                                    Ok(Ok(())) => {
                                        c.enriched.fetch_add(1, Ordering::Relaxed);
                                    }
                                    Ok(Err(e)) => {
                                        c.failed.fetch_add(1, Ordering::Relaxed);
                                        c.failed_paths
                                            .lock()
                                            .unwrap_or_else(|e| e.into_inner())
                                            .push(path.clone());
                                        tracing::warn!(
                                            item_id = %item_id,
                                            path = %path,
                                            error = %e,
                                            "item enrichment failed"
                                        );
                                    }
                                    Err(_elapsed) => {
                                        c.failed.fetch_add(1, Ordering::Relaxed);
                                        c.failed_paths
                                            .lock()
                                            .unwrap_or_else(|e| e.into_inner())
                                            .push(path.clone());
                                        tracing::warn!(
                                            item_id = %item_id,
                                            path = %path,
                                            timeout_s = svc.per_item_timeout.as_secs(),
                                            "item enrichment timed out"
                                        );
                                    }
                                }
                            }
                            EnrichmentTask::Show { show_id, .. } => {
                                // Phase 3: the show arm drives the no-waste
                                // full-harvest path (show + seasons + episodes +
                                // provider ids + trailers) from one resolution.
                                // A generous timeout keeps a wedged provider
                                // from holding the worker (and the run's
                                // `pending_shows` finalize gate) forever — a
                                // show fan-out may legitimately take several
                                // per-item budgets (per-season + per-person
                                // calls).
                                let timed = tokio::time::timeout(
                                    svc.per_item_timeout.saturating_mul(4),
                                    svc.enrich_show_full(show_id.clone()),
                                )
                                .await;
                                let c = enrichment_counters_for(&counters, &lid2);
                                match timed {
                                    Ok(Ok(res)) => {
                                        // Surface episodes written on the
                                        // progress event (D7) — a TV-only run
                                        // has zeros in the item counters, so
                                        // the episode count is its real signal.
                                        c.episodes_written
                                            .fetch_add(res.episodes_written, Ordering::Relaxed);
                                        c.shows_done.fetch_add(1, Ordering::Relaxed);
                                    }
                                    Ok(Err(e)) => {
                                        c.shows_failed.fetch_add(1, Ordering::Relaxed);
                                        tracing::warn!(
                                            show_id = %show_id,
                                            error = %e,
                                            "show enrichment failed"
                                        );
                                    }
                                    Err(_elapsed) => {
                                        c.shows_failed.fetch_add(1, Ordering::Relaxed);
                                        tracing::warn!(
                                            show_id = %show_id,
                                            timeout_s = svc.per_item_timeout.as_secs() * 4,
                                            "show enrichment timed out"
                                        );
                                    }
                                }
                            }
                        }

                        // Show tasks publish their own progress tick so a
                        // TV-only run (zero item tasks) reports live episode
                        // progress (D7): `episodes_written` is its real signal.
                        // `done`/`total` stay on the item counters so show
                        // tasks never inflate the per-item ratio.
                        if matches!(task, EnrichmentTask::Show { .. }) {
                            let c = enrichment_counters_for(&counters, &lid2);
                            events
                                .publish(&BulkEnrichmentProgress {
                                    library_id: lid2.clone(),
                                    done: c.total_processed.load(Ordering::Relaxed),
                                    total: c.enqueued_total.load(Ordering::Relaxed),
                                    enriched: c.enriched.load(Ordering::Relaxed),
                                    skipped: 0,
                                    failed: c.failed.load(Ordering::Relaxed),
                                    episodes_written: c.episodes_written.load(Ordering::Relaxed),
                                    shows_done: c.shows_done.load(Ordering::Relaxed),
                                    shows_failed: c.shows_failed.load(Ordering::Relaxed),
                                    failed_paths: Vec::new(),
                                    run_complete: false,
                                })
                                .await;
                        }

                        // Only item tasks feed the progress counters. Show
                        // tasks (show-level metadata) run in the background but
                        // must not inflate the item-level progress the UI
                        // reports — a library with 117 items + 3 shows reports
                        // 117/117, not 120.
                        if matches!(task, EnrichmentTask::Item { .. }) {
                            let c = enrichment_counters_for(&counters, &lid2);
                            let prev = c.total_processed.fetch_add(1, Ordering::Relaxed);
                            let tp = prev + 1;
                            let total = c.enqueued_total.load(Ordering::Relaxed);

                            let interval = crate::util::progress_interval(tp);
                            if tp.is_multiple_of(interval) || tp >= total {
                                // The accumulated failure list is only cloned on
                                // the terminal event — cloning it on every
                                // progress event is O(n²) in failures (the
                                // `failed` counter carries the interim count).
                                let is_terminal = tp >= total;
                                let paths = if is_terminal {
                                    c.failed_paths
                                        .lock()
                                        .unwrap_or_else(|e| e.into_inner())
                                        .clone()
                                } else {
                                    Vec::new()
                                };
                                events
                                    .publish(&BulkEnrichmentProgress {
                                        library_id: lid2.clone(),
                                        done: tp,
                                        total,
                                        enriched: c.enriched.load(Ordering::Relaxed),
                                        skipped: 0,
                                        failed: c.failed.load(Ordering::Relaxed),
                                        episodes_written: c
                                            .episodes_written
                                            .load(Ordering::Relaxed),
                                        shows_done: c.shows_done.load(Ordering::Relaxed),
                                        shows_failed: c.shows_failed.load(Ordering::Relaxed),
                                        failed_paths: paths,
                                        run_complete: false,
                                    })
                                    .await;
                            }
                        }

                        // Completion check — every task-completion path funnels
                        // through here (item arm, show arm, and both panic arms
                        // below), so a run can never be left at 'running'.
                        match &task {
                            EnrichmentTask::Show { .. } => {
                                note_show_finished_for(&counters, &lid2);
                            }
                            EnrichmentTask::Item { .. } => {}
                        }
                        maybe_finalize(&counters, &lid2, &write_actor, &events).await;
                    })
                    .catch_unwind()
                    .await;

                    if let Err(panic) = outcome {
                        let msg = panic
                            .downcast_ref::<&str>()
                            .map(|s| s.to_string())
                            .or_else(|| panic.downcast_ref::<String>().cloned())
                            .unwrap_or_else(|| "unknown panic".to_owned());
                        match &task {
                            EnrichmentTask::Item { item_id, path, .. } => {
                                let c = enrichment_counters_for(&counters, &lid);
                                c.failed.fetch_add(1, Ordering::Relaxed);
                                c.total_processed.fetch_add(1, Ordering::Relaxed);
                                tracing::error!(
                                    item_id = %item_id,
                                    path = %path,
                                    panic = %msg,
                                    "enrichment pool worker: task panicked — continuing"
                                );
                                maybe_finalize(&counters, &lid, &write_actor, &events).await;
                            }
                            EnrichmentTask::Show { show_id, .. } => {
                                tracing::error!(
                                    show_id = %show_id,
                                    panic = %msg,
                                    "enrichment pool worker: show task panicked — continuing"
                                );
                                // A panicked show task still counts as finished:
                                // without this, `pending_shows` stays positive,
                                // `shows_done` never becomes true, and the run
                                // sticks at 'running' until a restart.
                                note_show_finished_for(&counters, &lid);
                                maybe_finalize(&counters, &lid, &write_actor, &events).await;
                            }
                        }
                    }
                }
            });
        }

        pool
    }

    /// Enqueue a show — and every episode of it still missing enrichment — for
    /// enrichment through the worker pool.
    ///
    /// This is the admin's "enrich this TV show" flow (the health page action
    /// and `POST /shows/{id}/enrich`). It enqueues a **single**
    /// [`EnrichmentTask::Show`] — `EnrichShowFull` writes the whole
    /// show → season → episode tree (NFO/override-preserving) in one pass, so
    /// per-episode `Item` tasks would only re-run the same provider searches
    /// and re-clobber the rows it just wrote. Progress rides on
    /// `episodes_written` (D7). The task is routed through the same
    /// [`enqueue`](EnrichmentWorkerPool::enqueue) path as scan batches — never
    /// a direct channel send — so `pending_shows` accounting stays symmetric.
    ///
    /// Run lifecycle: if no enrichment run is already active for the show's
    /// library (i.e. this is a standalone admin trigger rather than an append to
    /// an in-flight scan), a tracked run is started and stamped `running` so the
    /// batch shows progress, marks the library busy (a concurrent scan is
    /// rejected 409), and is finalized once both the show and its episodes are
    /// done. If a run IS active, the tasks simply append to it. The cold-scan
    /// pipeline (`enrich_library` / the orchestrator) is untouched.
    pub async fn enqueue_show(&self, show_id: ShowId) -> Result<(), EnrichmentError> {
        let pool = self
            .worker_pool
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .ok_or_else(|| {
                EnrichmentError::Provider(ProviderError::ProviderFailure(
                    "enrichment pool not spawned — call spawn_pool first".into(),
                ))
            })?;

        let show = tv_show::find_by_id(&self.pool, show_id.clone()).await?;
        let library_id = show.library_id;

        // A single Show task — `EnrichShowFull` covers every present episode.
        let tasks: Vec<EnrichmentTask> = vec![EnrichmentTask::Show {
            show_id: show.id.clone(),
            library_id: library_id.clone(),
        }];

        // Start a tracked run for a standalone admin trigger; if a run is
        // already active (an in-flight scan), just append — do not reset its
        // counters (that would clobber the scan). Serialize the whole start
        // sequence per library so two concurrent triggers can't both read
        // `!active()` and reset each other's counters.
        let start_lock = pool.run_start_lock(&library_id);
        let _start_guard = start_lock.lock().await;
        if !pool.active(&library_id) {
            pool.note_run_started(&library_id);
            // Show-only run: the persisted item total stays 0 (show tasks ride
            // on `pending_shows`); finalization writes done(0,0,0).
            self.write_enrichment_running(&library_id, 0).await;

            // Enqueue after starting the run. If enqueue fails (worker channel
            // closed), nothing was queued — revert the run so the library isn't
            // left stuck `running`/busy with no way to finalize.
            if let Err(e) = pool.enqueue(tasks).await {
                pool.note_run_aborted(&library_id);
                self.write_enrichment_idle(&library_id).await;
                return Err(e);
            }
            tracing::info!(
                %library_id,
                show_id = %show.id,
                "admin: enqueued show enrichment (started run)"
            );
            Ok(())
        } else {
            // Appending to an active run. The persisted `running` total is the
            // item count, which this show-only batch does not change — leave it
            // untouched so `maybe_finalize`'s idempotency guard still matches.
            pool.enqueue(tasks).await?;
            tracing::info!(
                %library_id,
                show_id = %show.id,
                "admin: enqueued show enrichment (appended to active run)"
            );
            Ok(())
        }
    }

    /// Stamp the library's enrichment pipeline as `running` with an enqueue-
    /// snapshot total (the number of episode items being enqueued via the
    /// show flow). Fire-and-forget write through the WriteActor; mirrors the
    /// orchestrator's `write_pipeline_status` for the enrichment pool. Show
    /// tasks ride on the in-memory `pending_shows` counter, so the persisted
    /// `enrichment_total` is the item count (progress-event-consistent).
    async fn write_enrichment_running(&self, library_id: &LibraryId, item_total: i64) {
        let (tx, rx) = oneshot::channel();
        let Ok(_) = self.write_actor.send_low(WriteCommand::GenericUpdate {
            table: TableName::Libraries,
            set_columns: vec![
                "enrichment_status",
                "enrichment_done",
                "enrichment_total",
                "enrichment_failed",
                "enrichment_episodes_written",
            ],
            set_values: vec![
                SqlValue::text("running"),
                SqlValue::integer(0),
                SqlValue::integer(item_total),
                SqlValue::integer(0),
                // Fresh run: clear the previous run's episodes-written too.
                SqlValue::integer(0),
            ],
            filter_columns: vec!["id"],
            filter_values: vec![SqlValue::text(library_id.as_str())],
            reply: tx,
        }) else {
            tracing::error!(%library_id, "failed to stamp enrichment running (show flow)");
            return;
        };
        let _ = rx.await;
    }

    /// Revert a `running` stamp to `idle` after a run-start enqueue failed
    /// (nothing is queued, so the pool never finalizes it). Fire-and-forget;
    /// the boot-time reconciliation would also clear a leftover `running` row.
    async fn write_enrichment_idle(&self, library_id: &LibraryId) {
        let (tx, rx) = oneshot::channel();
        let Ok(_) = self.write_actor.send_low(WriteCommand::GenericUpdate {
            table: TableName::Libraries,
            set_columns: vec!["enrichment_status", "enrichment_total"],
            set_values: vec![SqlValue::text("idle"), SqlValue::integer(0)],
            filter_columns: vec!["id"],
            filter_values: vec![SqlValue::text(library_id.as_str())],
            reply: tx,
        }) else {
            tracing::error!(%library_id, "failed to revert enrichment to idle (show flow)");
            return;
        };
        let _ = rx.await;
    }

    /// Enrich a single media item by its ID.
    ///
    /// Metadata only — probing is handled independently by [`ProbeService`].
    ///
    /// Network I/O (provider search + fetch) is gated through the
    /// rate-limiting queue so concurrent callers don't hammer providers.
    /// All database writes happen inside a single transaction — a crash
    /// mid-enrichment rolls back, leaving no partial state. A `restriction`
    /// rejects restricted items (404) so a restricted user cannot access the
    /// content via the enrichment trigger.
    pub async fn enrich_item(
        &self,
        item_id: ItemId,
        restriction: Option<&ContentRestriction>,
    ) -> Result<(), EnrichmentError> {
        assert_item_viewable(&self.pool, restriction, item_id.clone()).await?;

        // 1. Load the media item with library info.
        let item = media_item::find_with_library_by_id(&self.pool, item_id.clone()).await?;
        let library_id = item.library_id;
        let library_type = LibraryType::from_str(&item.library_type).map_err(|_| {
            EnrichmentError::Repository(ModelError::InvalidLibraryType(item.library_type.clone()))
        })?;

        // 2. Parse filename for search query.
        let parsed = match filename_parser::parse_filename(Path::new(&item.path), &library_type) {
            Some(parsed) => parsed,
            None => {
                // Unparseable name — still surface a human-readable title (the
                // file stem) so the item never shows a bare id. The item is
                // still reported as a failure; this is presentation only.
                let stem = Path::new(&item.path)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .map(|s| s.to_owned())
                    .unwrap_or_else(|| item.path.clone());
                self.note_fallback_title(item_id.clone(), stem, false).await;
                return Err(EnrichmentError::UnparseableFilename(item.path.clone()));
            }
        };

        // 3. Get metadata — NFO-first, fall back to network providers.
        //    Gated through the rate-limiting queue: concurrent enrich_item
        //    callers serialise on network I/O, protecting provider APIs.
        let resolve = {
            let this = self.clone();
            let path = item.path.clone();
            let parsed = parsed.clone();
            let lt = library_type;
            self.queue
                .run(move || {
                    let this = this.clone();
                    let path = path.clone();
                    let parsed = parsed.clone();
                    async move { this.resolve_metadata_by_path(&path, &parsed, &lt).await }
                })
                .await
        };
        // On any provider/gateway/NFO failure, write a filename-title fallback
        // (best effort) before reporting the item as failed. An AMBIGUOUS
        // match flags the fallback for review (never store a maybe-wrong
        // match — the admin resolves it). A successful resolve is always a
        // confident match, so the write is never flagged.
        let provider_metadata = match resolve {
            Ok(resolved) => resolved,
            Err(e) => {
                let ambiguous = Self::is_ambiguous(&e);
                self.note_fallback_title(item_id.clone(), parsed.title.clone(), ambiguous)
                    .await;
                return Err(e);
            }
        };

        // 4. Send write command to the WriteActor — all writes atomic.
        let (tx, rx) = oneshot::channel();
        self.write_actor
            .send_low(WriteCommand::EnrichItem {
                item_id: item_id.clone(),
                library_id,
                metadata: provider_metadata.clone(),
                parsed,
                library_type,
                needs_review: false,
                reply: tx,
            })
            .map_err(|e| {
                EnrichmentError::Provider(ProviderError::ProviderFailure(format!(
                    "write actor not available: {e}"
                )))
            })?;

        match rx.await {
            Ok(Ok(_)) => {}
            Ok(Err(e)) => {
                return Err(EnrichmentError::Repository(ModelError::DatabaseError(
                    e.to_string(),
                )));
            }
            Err(_) => {
                return Err(EnrichmentError::Provider(ProviderError::ProviderFailure(
                    "write actor disconnected".into(),
                )));
            }
        }

        // 5. Publish the enrichment fact.
        self.events
            .publish(&ItemMetadataUpdated {
                item_id: item_id.clone(),
                provider: provider_metadata.provider.clone(),
            })
            .await;

        // 6. Warm the local artwork cache (ADR-068) — lenient and async.
        self.spawn_image_prefetch(ImagePrefetchOwner::Item(item_id));

        Ok(())
    }

    /// Route one scan-driven item to the right write path (ADR-067 D8):
    /// movies take the no-waste `enrich_item_full` (provider ids + trailers +
    /// extended columns); music and lone TV episodes keep the classic
    /// `enrich_item` (item linkage, same extended columns).
    pub async fn enrich_item_or_full(&self, item_id: ItemId) -> Result<(), EnrichmentError> {
        let item = media_item::find_with_library_by_id(&self.pool, item_id.clone()).await?;
        let library_type = LibraryType::from_str(&item.library_type).map_err(|_| {
            EnrichmentError::Repository(ModelError::InvalidLibraryType(item.library_type.clone()))
        })?;
        if library_type == LibraryType::Movie {
            self.enrich_item_full(item_id).await.map(|_| ())
        } else {
            self.enrich_item(item_id, None).await
        }
    }

    /// Best-effort: write a bare filename-title `media_metadata` row so a
    /// failed item shows its file name instead of a bare id. Never masks the
    /// original enrichment error — failures here are only logged. Uses the
    /// generic upsert command (ADR-014): `ON CONFLICT(media_item_id)` so a
    /// later real enrich (also an upsert) or a repeated failure overwrites it.
    ///
    /// `needs_review` is true when the failure was an AMBIGUOUS match —
    /// the row then lands in the health page's needs-review bucket so the
    /// admin resolves it manually instead of a maybe-wrong match being stored.
    async fn note_fallback_title(&self, item_id: ItemId, title: String, needs_review: bool) {
        let now = crate::util::now_secs();
        let Ok(now) = now else {
            return;
        };
        if let Err(e) = self
            .write_actor
            .upsert(
                WritePriority::Low,
                TableName::MediaMetadata,
                vec![
                    "id",
                    "media_item_id",
                    "title",
                    "provider",
                    "needs_review",
                    "created_at",
                    "updated_at",
                ],
                vec![
                    SqlValue::Text(MediaMetadataId::new().to_string()),
                    SqlValue::Text(item_id.to_string()),
                    SqlValue::Text(title),
                    SqlValue::Text("fallback".to_string()),
                    SqlValue::Integer(i64::from(needs_review)),
                    SqlValue::Integer(now),
                    SqlValue::Integer(now),
                ],
                vec!["media_item_id"],
                vec!["title", "provider", "needs_review", "updated_at"],
            )
            .await
        {
            tracing::debug!(id = %item_id, error = %e, "fallback title write failed");
        }
    }

    /// True when an enrichment failure was an ambiguous match — those
    /// items get a needs-review fallback row instead of silent no-metadata.
    fn is_ambiguous(e: &EnrichmentError) -> bool {
        matches!(e, EnrichmentError::Gateway(GatewayError::Ambiguous))
    }

    /// The distinct match-provider display names configured on this server —
    /// the health page's manual-resolve provider picker.
    pub fn provider_names(&self) -> Vec<String> {
        self.gateway.match_provider_names()
    }

    /// The default (first-configured) match provider for a library type — the
    /// manual-resolve modal's preselect.
    pub fn default_provider_for(&self, library_type: &LibraryType) -> Option<String> {
        self.gateway.default_provider_for(library_type)
    }

    /// Run a raw search against one named provider for an item's library type,
    /// returning every candidate. The admin picks from these in the health
    /// page's manual-resolve modal — the gateway's auto-selection is bypassed.
    pub async fn search_provider_for_item(
        &self,
        item_id: ItemId,
        provider: &str,
        query: &str,
    ) -> Result<Vec<ProviderSearchResult>, EnrichmentError> {
        let item = media_item::find_with_library_by_id(&self.pool, item_id).await?;
        let library_type = LibraryType::from_str(&item.library_type).map_err(|_| {
            EnrichmentError::Repository(ModelError::InvalidLibraryType(item.library_type.clone()))
        })?;
        self.gateway
            .search_provider(provider, query, &library_type)
            .await
            .map_err(EnrichmentError::Gateway)
    }

    /// Run a raw search against one named provider for a whole TV show
    /// (LibraryType::Tv), returning every candidate — the health page's
    /// manual-resolve modal for an unresolved show. The show is loaded first
    /// so a bad `show_id` is a 404 before any provider call.
    pub async fn search_provider_for_show(
        &self,
        show_id: ShowId,
        provider: &str,
        query: &str,
    ) -> Result<Vec<ProviderSearchResult>, EnrichmentError> {
        tv_show::find_by_id(&self.pool, show_id).await?;
        self.gateway
            .search_provider(provider, query, &LibraryType::Tv)
            .await
            .map_err(EnrichmentError::Gateway)
    }

    /// Await the result of a sent `EnrichItem`/`EnrichItemFull` write command,
    /// mapping write errors / disconnects into [`EnrichmentError`]. Generic over
    /// the reply payload (u64 for `EnrichItem`, counts for `EnrichItemFull`).
    async fn await_enrich_reply<T>(
        send: Result<(), mariner_db::write_actor::WriteError>,
        rx: oneshot::Receiver<Result<T, mariner_db::write_actor::WriteError>>,
    ) -> Result<(), EnrichmentError> {
        send.map_err(|e| {
            EnrichmentError::Provider(ProviderError::ProviderFailure(format!(
                "write actor not available: {e}"
            )))
        })?;
        match rx.await {
            Ok(Ok(_)) => Ok(()),
            Ok(Err(e)) => Err(EnrichmentError::Repository(ModelError::DatabaseError(
                e.to_string(),
            ))),
            Err(_) => Err(EnrichmentError::Provider(ProviderError::ProviderFailure(
                "write actor disconnected".into(),
            ))),
        }
    }

    /// Apply a provider entry (fetched by its provider id) to an item — the
    /// health page's manual-resolve confirm step. The admin explicitly picked
    /// this entry, so `needs_review` is always cleared.
    pub async fn apply_provider_metadata(
        &self,
        item_id: ItemId,
        provider: &str,
        provider_id: &str,
    ) -> Result<(), EnrichmentError> {
        let item = media_item::find_with_library_by_id(&self.pool, item_id.clone()).await?;
        let library_type = LibraryType::from_str(&item.library_type).map_err(|_| {
            EnrichmentError::Repository(ModelError::InvalidLibraryType(item.library_type.clone()))
        })?;

        // The filename parse drives TV season linkage; an unparsable name still
        // applies the metadata, only the linkage is skipped.
        let parsed = filename_parser::parse_filename(Path::new(&item.path), &library_type)
            .unwrap_or_else(|| ParsedFilename {
                title: String::new(),
                year: None,
                season: None,
                episodes: vec![],
                album_hint: None,
                artist_hint: None,
                track_number: None,
            });

        let metadata = self
            .gateway
            .fetch_provider_details(provider, provider_id, &library_type)
            .await
            .map_err(EnrichmentError::Gateway)?;

        // Movies route through `EnrichItemFull` — the no-waste path that also
        // seeds provider ids + persists the full field set + trailers. TV/music
        // keep the classic `EnrichItem` (they need item linkage). Both are
        // awaited the same way and yield `()`.
        let outcome: Result<(), EnrichmentError> = match library_type {
            LibraryType::Movie => {
                let (tx, rx) = oneshot::channel();
                let send = self.write_actor.send_low(WriteCommand::EnrichItemFull {
                    item_id: item_id.clone(),
                    library_id: item.library_id,
                    metadata: metadata.clone(),
                    library_type: LibraryType::Movie,
                    needs_review: false,
                    reply: tx,
                });
                Self::await_enrich_reply(send, rx).await
            }
            _ => {
                let (tx, rx) = oneshot::channel();
                let send = self.write_actor.send_low(WriteCommand::EnrichItem {
                    item_id: item_id.clone(),
                    library_id: item.library_id,
                    metadata: metadata.clone(),
                    parsed,
                    library_type,
                    needs_review: false,
                    reply: tx,
                });
                Self::await_enrich_reply(send, rx).await
            }
        };
        outcome?;

        // Warm the local artwork cache (ADR-068) — lenient and async; the
        // write already committed, so a slow CDN must not delay the item.
        self.spawn_image_prefetch(ImagePrefetchOwner::Item(item_id.clone()));

        self.events
            .publish(&ItemMetadataUpdated {
                item_id,
                provider: metadata.provider.clone(),
            })
            .await;

        Ok(())
    }

    /// Apply a provider entry (fetched by its provider id) to a whole TV show —
    /// the health page's manual-resolve confirm step for an unresolved show.
    /// The admin explicitly picked this entry, so there is no `needs_review` to
    /// clear (shows carry none). Routes through the FULL write path
    /// ([`WriteCommand::EnrichShowFull`]) — the same one scans use — so a manual
    /// re-pick via a *different* provider records that provider's ids in the
    /// `provider_ids` registry, persists the full show/season/episode tree +
    /// cast + trailers, and never clobbers the earlier provider's registry rows
    /// (the Request-C parity fix).
    pub async fn apply_provider_metadata_for_show(
        &self,
        show_id: ShowId,
        provider: &str,
        provider_id: &str,
    ) -> Result<mariner_db::write_actor::EnrichShowFullResult, EnrichmentError> {
        // Validate the show exists and get its library id, mirroring the item
        // path.
        let show = tv_show::find_by_id(&self.pool, show_id.clone()).await?;
        let library_id = show.library_id;

        let metadata = self
            .gateway
            .fetch_provider_details(provider, provider_id, &LibraryType::Tv)
            .await
            .map_err(EnrichmentError::Gateway)?;

        // Send write command to the WriteActor — all writes atomic.
        let (tx, rx) = oneshot::channel();
        self.write_actor
            .send_low(WriteCommand::EnrichShowFull {
                show_id: show_id.clone(),
                library_id,
                metadata,
                reply: tx,
            })
            .map_err(|e| {
                EnrichmentError::Provider(ProviderError::ProviderFailure(format!(
                    "write actor not available: {e}"
                )))
            })?;

        match rx.await {
            Ok(Ok(res)) => {
                // Warm the local artwork cache (ADR-068) — lenient and async.
                self.spawn_image_prefetch(ImagePrefetchOwner::Show(show_id));
                Ok(res)
            }
            Ok(Err(e)) => Err(EnrichmentError::Repository(ModelError::DatabaseError(
                e.to_string(),
            ))),
            Err(_) => Err(EnrichmentError::Provider(ProviderError::ProviderFailure(
                "write actor disconnected".into(),
            ))),
        }
    }
    ///
    /// Searches providers using the show's title, then populates poster_url,
    /// overview, year, content_rating on the show and name on each season.
    ///
    /// Idempotent: returns immediately if the show already has poster
    /// metadata and all seasons have names (avoids redundant provider calls
    /// on re-scans).
    pub async fn enrich_show(&self, show_id: ShowId) -> Result<(), EnrichmentError> {
        let show = tv_show::find_by_id(&self.pool, show_id.clone()).await?;

        // Early-exit: if the show already has poster metadata AND every
        // season has a name, there's nothing to do. (Season `poster_url` is NOT
        // part of completeness — providers routinely omit per-season posters,
        // so requiring it would leave a show perpetually "missing" and
        // un-enrichable. `execute_enrich_show` still writes a season poster
        // when the provider supplies one.)
        if show.poster_url.is_some() {
            let seasons = tv_season::find_by_show_id(&self.pool, show.id.clone()).await?;
            if seasons.iter().all(|s| s.name.is_some()) {
                return Ok(());
            }
        }

        // Search providers for show-level metadata.
        let parsed = ParsedFilename {
            title: show.title.clone(),
            year: show.year,
            season: None,
            episodes: vec![],
            album_hint: None,
            artist_hint: None,
            track_number: None,
        };

        let metadata = self
            .gateway
            .resolve(&parsed, &LibraryType::Tv)
            .await
            .map_err(EnrichmentError::Gateway)?;

        // Send write command to the WriteActor — all writes atomic.
        let (tx, rx) = oneshot::channel();
        self.write_actor
            .send_low(WriteCommand::EnrichShow {
                show_id: show.id,
                metadata,
                reply: tx,
            })
            .map_err(|e| {
                EnrichmentError::Provider(ProviderError::ProviderFailure(format!(
                    "write actor not available: {e}"
                )))
            })?;

        match rx.await {
            Ok(Ok(_)) => Ok(()),
            Ok(Err(e)) => Err(EnrichmentError::Repository(ModelError::DatabaseError(
                e.to_string(),
            ))),
            Err(_) => Err(EnrichmentError::Provider(ProviderError::ProviderFailure(
                "write actor disconnected".into(),
            ))),
        }
    }

    /// Enrich a TV show AND its full season → episode subtree in one pass
    /// (ADI-001 / ADR-067 no-waste path — Phase 3). Resolves the show's metadata
    /// (via its stored canonical provider id when present, else a title search),
    /// then sends one [`WriteCommand::EnrichShowFull`] that updates the show,
    /// seasons, episodes (NFO/override-preserving), records provider ids, and
    /// persists trailers.
    ///
    /// Returns the write counts so callers can report progress without
    /// inflating the per-item ratio (D7).
    pub async fn enrich_show_full(
        &self,
        show_id: ShowId,
    ) -> Result<EnrichShowFullResult, EnrichmentError> {
        let show = tv_show::find_by_id(&self.pool, show_id.clone()).await?;
        let library_id = show.library_id.clone();

        // Resolve metadata: prefer the show's already-stored canonical provider
        // id (full-harvest fetch_details path); fall back to a title search for
        // shows that have never been resolved (mirrors `enrich_show`).
        let metadata = if let (Some(provider), Some(pid)) = (&show.provider, &show.provider_id) {
            self.gateway
                .fetch_provider_details(provider, pid, &LibraryType::Tv)
                .await
                .map_err(EnrichmentError::Gateway)?
        } else {
            let parsed = ParsedFilename {
                title: show.title.clone(),
                year: show.year,
                season: None,
                episodes: vec![],
                album_hint: None,
                artist_hint: None,
                track_number: None,
            };
            let metadata = self
                .gateway
                .resolve(&parsed, &LibraryType::Tv)
                .await
                .map_err(EnrichmentError::Gateway)?;
            metadata
        };

        // Send write command to the WriteActor — all writes atomic.
        let (tx, rx) = oneshot::channel();
        self.write_actor
            .send_low(WriteCommand::EnrichShowFull {
                show_id: show_id.clone(),
                library_id,
                metadata,
                reply: tx,
            })
            .map_err(|e| {
                EnrichmentError::Provider(ProviderError::ProviderFailure(format!(
                    "write actor not available: {e}"
                )))
            })?;

        match rx.await {
            Ok(Ok(res)) => {
                // Warm the local artwork cache (ADR-068) — lenient and async.
                self.spawn_image_prefetch(ImagePrefetchOwner::Show(show_id));
                Ok(res)
            }
            Ok(Err(e)) => Err(EnrichmentError::Repository(ModelError::DatabaseError(
                e.to_string(),
            ))),
            Err(_) => Err(EnrichmentError::Provider(ProviderError::ProviderFailure(
                "write actor disconnected".into(),
            ))),
        }
    }

    /// Enrich a single media item (movie/music, or a lone episode) with the
    /// full no-waste metadata set (ADR-067 D8): `status`/`tagline`/`budget`/
    /// `revenue`/`vote_*`/`original_*` on `media_metadata`, remote ids
    /// → `provider_ids`, and trailers → `media_item_trailers`. Returns the
    /// item-write count. Scan-driven movie libraries route through this (the
    /// movie half of the no-waste contract), while music and lone TV episodes
    /// keep the classic [`Self::enrich_item`].
    pub async fn enrich_item_full(
        &self,
        item_id: ItemId,
    ) -> Result<EnrichItemFullResult, EnrichmentError> {
        let item = media_item::find_with_library_by_id(&self.pool, item_id.clone()).await?;
        let library_id = item.library_id;
        let library_type = LibraryType::from_str(&item.library_type).map_err(|_| {
            EnrichmentError::Repository(ModelError::InvalidLibraryType(item.library_type.clone()))
        })?;

        let parsed = match filename_parser::parse_filename(Path::new(&item.path), &library_type) {
            Some(parsed) => parsed,
            None => {
                // Same presentation fallback as `enrich_item`: surface a
                // human-readable title so the item never shows a bare id.
                let stem = Path::new(&item.path)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .map(|s| s.to_owned())
                    .unwrap_or_else(|| item.path.clone());
                self.note_fallback_title(item_id.clone(), stem, false).await;
                return Err(EnrichmentError::UnparseableFilename(item.path.clone()));
            }
        };

        let metadata = {
            let this = self.clone();
            let path = item.path.clone();
            let parsed = parsed.clone();
            let fallback_title = parsed.title.clone();
            let lt = library_type;
            match self
                .queue
                .run(move || {
                    let this = this.clone();
                    let path = path.clone();
                    let parsed = parsed.clone();
                    async move { this.resolve_metadata_by_path(&path, &parsed, &lt).await }
                })
                .await
            {
                Ok(resolved) => resolved,
                // An ambiguous match stores nothing — write a needs-review
                // fallback row (health page → admin manual resolve) instead of
                // a maybe-wrong provider match. Other failures keep the plain
                // fallback (missing-metadata bucket).
                Err(e) => {
                    let ambiguous = Self::is_ambiguous(&e);
                    self.note_fallback_title(item_id.clone(), fallback_title, ambiguous)
                        .await;
                    return Err(e);
                }
            }
        };

        let (tx, rx) = oneshot::channel();
        self.write_actor
            .send_low(WriteCommand::EnrichItemFull {
                item_id,
                library_id,
                metadata,
                library_type,
                needs_review: false,
                reply: tx,
            })
            .map_err(|e| {
                EnrichmentError::Provider(ProviderError::ProviderFailure(format!(
                    "write actor not available: {e}"
                )))
            })?;

        match rx.await {
            Ok(Ok(res)) => Ok(res),
            Ok(Err(e)) => Err(EnrichmentError::Repository(ModelError::DatabaseError(
                e.to_string(),
            ))),
            Err(_) => Err(EnrichmentError::Provider(ProviderError::ProviderFailure(
                "write actor disconnected".into(),
            ))),
        }
    }

    /// Enrich all items in a library that lack metadata (or are flagged `needs_review`).
    ///
    /// Synchronous convenience for tests and benchmarks. Production scans use
    /// [`EnrichmentWorkerPool`] via [`spawn_pool`](Self::spawn_pool) — the
    /// orchestrator enqueues tasks and the scan completes immediately.
    pub async fn enrich_library(
        &self,
        library_id: LibraryId,
        cancel: Arc<AtomicBool>,
    ) -> Result<EnrichmentReport, EnrichmentError> {
        let items = self.find_enrichable_items(library_id.clone()).await?;
        let total = items.len();

        let mut report = EnrichmentReport {
            items_processed: total,
            items_enriched: 0,
            items_skipped: 0,
            items_failed: 0,
            failures: Vec::new(),
        };

        // Phase 1: metadata enrichment (sequential, rate-limited).
        // Progress logging interval: every 100 items or every item for small libs.
        let log_interval = if total <= 100 { 1 } else { 100 };

        // One batched pre-check instead of a row-at-a-time probe per item:
        // items enriched between the pre-filter and now are skipped. A DB
        // error here is best-effort — the same as the old per-item guard.
        let ids: Vec<ItemId> = items.iter().map(|i| i.id.clone()).collect();
        let by_item: std::collections::HashMap<ItemId, media_metadata::MediaMetadata> =
            match media_metadata::find_by_media_item_ids(&self.pool, &ids).await {
                Ok(rows) => rows
                    .into_iter()
                    .map(|m| (m.media_item_id.clone(), m))
                    .collect(),
                Err(_) => std::collections::HashMap::new(),
            };

        for (i, item) in items.iter().enumerate() {
            // Check for cancellation before dispatching.
            if cancel.load(Ordering::Relaxed) {
                // Items before the break were already enriched; items after
                // the break are skipped entirely.
                break;
            }

            // Pre-check: skip items that were enriched between the
            // pre-filter and now (rare race, but cheap to catch).
            if let Some(existing) = by_item.get(&item.id) {
                if !existing.needs_review {
                    report.items_skipped += 1;
                    continue;
                }
            }

            // enrich_item acquires its own semaphore permit for network I/O.
            let item_id = item.id.clone();
            let item_path = item.path.clone();

            // Per-item timeout: configurable via [enrichment] per_item_timeout_seconds.
            // Movies route through the no-waste `enrich_item_full` (D8).
            let result =
                tokio::time::timeout(self.per_item_timeout, self.enrich_item_or_full(item_id))
                    .await;

            match result {
                Ok(Ok(())) => report.items_enriched += 1,
                Ok(Err(e)) => {
                    report.items_failed += 1;
                    tracing::warn!(
                        item_id = %item.id,
                        path = %item_path,
                        error = %e,
                        "item enrichment failed"
                    );
                    report.failures.push(EnrichmentFailure {
                        item_id: item.id.clone(),
                        path: item_path,
                        reason: e.to_string(),
                    });
                }
                Err(_elapsed) => {
                    // Timeout.
                    let timeout_secs = self.per_item_timeout.as_secs();
                    report.items_failed += 1;
                    tracing::warn!(
                        item_id = %item.id,
                        path = %item_path,
                        timeout_s = timeout_secs,
                        "item enrichment timed out"
                    );
                    report.failures.push(EnrichmentFailure {
                        item_id: item.id.clone(),
                        path: item_path,
                        reason: format!("enrichment timed out after {timeout_secs}s"),
                    });
                }
            }

            // Progress observability: publish a progress event every N items.
            // The caller (mariner binary with tracing) receives these via the
            // event bus and can log them.
            if (i + 1) % log_interval == 0 || i + 1 == total {
                self.events
                    .publish(&BulkEnrichmentProgress {
                        library_id: library_id.clone(),
                        done: (i + 1) as u64,
                        total: total as u64,
                        enriched: report.items_enriched as u64,
                        skipped: report.items_skipped as u64,
                        failed: report.items_failed as u64,
                        episodes_written: 0,
                        shows_done: 0,
                        shows_failed: 0,
                        failed_paths: Vec::new(),
                        // The loop's last tick is the run's terminal event
                        // (the direct-enrich path has no pool finalize step).
                        run_complete: i + 1 == total,
                    })
                    .await;
            }
        }

        Ok(report)
    }

    // ---- internal helpers ---------------------------------------------------

    /// Resolve metadata for a media item: try NFO first, fall back to network
    /// providers. Returns the resolved metadata — a successful resolve is
    /// always a confident match (ambiguous selections surface as errors).
    ///
    /// Takes a path string (not `&MediaItemWithLibrary`) so it can be called
    /// from inside the rate-limiting queue closure without borrowing the item.
    ///
    /// This is read-only / network I/O — no database writes.
    async fn resolve_metadata_by_path(
        &self,
        path: &str,
        parsed: &ParsedFilename,
        library_type: &LibraryType,
    ) -> Result<ProviderMetadata, EnrichmentError> {
        // NFO-first check: if a co-located .nfo file exists, use it.
        let nfo_path = mariner_providers::nfo_path_for(Path::new(path));
        if nfo_path.exists() {
            let nfo_path_clone = nfo_path.clone();
            let nfo_result =
                tokio::task::spawn_blocking(move || mariner_providers::import(&nfo_path_clone))
                    .await
                    .map_err(|e| {
                        EnrichmentError::Nfo(NfoError::IoError(format!(
                            "spawn_blocking failed: {e}"
                        )))
                    })?;

            match nfo_result {
                Ok(provider_metadata) => {
                    return Ok(provider_metadata);
                }
                Err(_e) => {
                    // NFO failed — fall through to network path.
                }
            }
        }

        // Network provider search and fetch.
        self.search_and_fetch(parsed, library_type).await
    }

    // ---- read helpers ----
    /// Find items in a library that need enrichment (no metadata, or
    /// metadata flagged `needs_review`). Uses a LEFT JOIN in SQL to avoid
    /// loading every item into memory for filtering.
    async fn find_enrichable_items(
        &self,
        library_id: LibraryId,
    ) -> Result<Vec<MediaItem>, EnrichmentError> {
        // SQL pushdown: single LEFT JOIN query, no materialisation.
        let items = media_item::find_enrichable_by_library_id(&self.pool, library_id).await?;
        Ok(items)
    }

    /// Delegate metadata resolution to the provider gateway.
    async fn search_and_fetch(
        &self,
        parsed: &ParsedFilename,
        library_type: &LibraryType,
    ) -> Result<ProviderMetadata, EnrichmentError> {
        self.gateway
            .resolve(parsed, library_type)
            .await
            .map_err(EnrichmentError::Gateway)
    }

    // ---- write helpers ----
    //
    // All write helpers now live in `crates/core/src/write_actor.rs`.
    // The actor's `execute_enrich_item` / `write_tv_linkage` /
    // `write_music_linkage` / `write_genres` / `write_cast` / `write_crew`
    // supersede the old `*_in_tx` functions that took a raw transaction.
}

// ---------------------------------------------------------------------------
// Internal helpers
// ---------------------------------------------------------------------------

// ---- tests ----

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::{DomainEvent, EventSubscriber};
    use crate::test_support;
    use mariner_db::models::media_item;
    use mariner_db::models::{library, PipelineStatus};
    use mariner_providers::gateway::Gateway;
    use mariner_providers::{
        MatchProvider, ProviderCastMember, ProviderCrewMember, ProviderMediaType, ProviderMetadata,
        ProviderSearchResult, ProviderSeason, RateLimit, StubProvider,
    };
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;
    use std::time::Instant;
    use tempfile::TempDir;

    /// Create a library, insert a media item, and return both.
    async fn setup_library_with_item(
        handle: &WriteActorHandle,
        lib_type: LibraryType,
        dir: &TempDir,
        filename: &str,
    ) -> (models::Library, MediaItem) {
        let lib = test_support::seed_library(
            handle,
            &format!("test-{}", lib_type.as_str()),
            lib_type,
            "",
        )
        .await;
        let t = lib.created_at;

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

        (lib, item)
    }

    fn stub_provider() -> Arc<dyn MatchProvider> {
        Arc::new(StubProvider::new())
    }

    async fn enrichment_service(
        pool: SqlitePool,
        write_actor: WriteActorHandle,
    ) -> EnrichmentService {
        let gateway = Gateway::new()
            .with_match_providers(LibraryType::Movie, vec![stub_provider()])
            .with_match_providers(LibraryType::Tv, vec![stub_provider(), stub_provider()])
            .with_match_providers(LibraryType::Music, vec![stub_provider()]);
        EnrichmentService::new_for_test(pool, gateway, EventBus::new(), write_actor).await
    }

    // ---- NFO-first test ----

    #[tokio::test]
    async fn enrich_item_with_nfo_skips_provider() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let dir = TempDir::new().expect("temp dir");

        let (_lib, _item) =
            setup_library_with_item(&handle, LibraryType::Movie, &dir, "Inception (2010).mkv")
                .await;

        // Write a co-located NFO file.
        let nfo_path = mariner_providers::nfo_path_for(&dir.path().join("Inception (2010).mkv"));
        let nfo_xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<movie>
    <title>Inception</title>
    <year>2010</year>
    <runtime>148</runtime>
    <plot>A dream within a dream.</plot>
    <mpaa>PG-13</mpaa>
</movie>"#;
        std::fs::write(&nfo_path, nfo_xml).expect("write nfo");

        // Create a provider that panics if called (proving it's never reached).
        struct PanicProvider;
        #[async_trait::async_trait]
        impl MatchProvider for PanicProvider {
            fn name(&self) -> &'static str {
                "panic"
            }
            async fn search(
                &self,
                _query: &str,
                _media_type: &LibraryType,
            ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
                panic!("provider.search should not be called when NFO exists");
            }
            async fn fetch_details(
                &self,
                _provider_id: &str,
            ) -> Result<ProviderMetadata, ProviderError> {
                panic!("provider.fetch_details should not be called when NFO exists");
            }
        }

        let gateway = Gateway::new()
            .with_match_providers(LibraryType::Movie, vec![Arc::new(PanicProvider)])
            .with_match_providers(
                LibraryType::Tv,
                vec![Arc::new(PanicProvider), Arc::new(PanicProvider)],
            )
            .with_match_providers(LibraryType::Music, vec![Arc::new(PanicProvider)]);
        let service =
            EnrichmentService::new_for_test(pool.clone(), gateway, EventBus::new(), handle.clone())
                .await;

        let item = media_item::find_by_id(&pool, _item.id)
            .await
            .expect("find item");
        let result = service.enrich_item(item.id.clone(), None).await;
        assert!(
            result.is_ok(),
            "enrichment should succeed via NFO: {:?}",
            result.err()
        );

        // Verify metadata was written.
        let meta = media_metadata::find_by_media_item_id(&pool, item.id)
            .await
            .expect("metadata should exist");
        assert_eq!(meta.title, "Inception");
        assert_eq!(meta.year, Some(2010));
    }

    // ---- Provider precedence tests ----

    #[tokio::test]
    async fn ambiguous_match_stores_nothing_and_flags_for_review() {
        // A1: never present a maybe-wrong match as correct — an ambiguous
        // match stores NO provider metadata; the item gets a fallback-title
        // row flagged needs_review so the health page's needs-review bucket
        // surfaces it for the admin's manual resolve.
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let dir = TempDir::new().expect("temp dir");

        // Use "Matrix" which matches 2 stub results (movie + TV).
        // No year in filename so the match remains ambiguous.
        let (_lib, item) =
            setup_library_with_item(&handle, LibraryType::Movie, &dir, "Matrix.mkv").await;

        let service = enrichment_service(pool.clone(), handle.clone()).await;
        let err = service
            .enrich_item(item.id.clone(), None)
            .await
            .expect_err("ambiguous match must fail enrichment");
        assert!(
            matches!(err, EnrichmentError::Gateway(GatewayError::Ambiguous)),
            "expected Gateway(Ambiguous), got {err:?}"
        );

        // No provider metadata — only the needs-review fallback title row.
        let meta = media_metadata::find_by_media_item_id(&pool, item.id)
            .await
            .expect("fallback row should exist");
        assert_eq!(meta.provider.as_deref(), Some("fallback"));
        assert!(
            meta.needs_review,
            "ambiguous match must be flagged for admin review"
        );
    }

    #[tokio::test]
    async fn successful_match_populates_all_related_tables() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let dir = TempDir::new().expect("temp dir");

        // Use "Full Test Movie" which matches the stub-full record with genres/cast/crew.
        let (_lib, item) = setup_library_with_item(
            &handle,
            LibraryType::Movie,
            &dir,
            "Full Test Movie (2020).mkv",
        )
        .await;

        let service = enrichment_service(pool.clone(), handle.clone()).await;
        service
            .enrich_item(item.id.clone(), None)
            .await
            .expect("enrichment should succeed");

        // Verify metadata.
        let meta = media_metadata::find_by_media_item_id(&pool, item.id.clone())
            .await
            .expect("metadata should exist");
        assert_eq!(meta.title, "Full Test Movie");
        assert_eq!(meta.year, Some(2020));

        // Verify genres.
        let genres = genre::find_genres_for_item(&pool, item.id.clone())
            .await
            .expect("find genres");
        assert!(!genres.is_empty(), "should have genres");
        let genre_names: Vec<&str> = genres.iter().map(|g| g.name.as_str()).collect();
        assert!(genre_names.contains(&"Action"));
        assert!(genre_names.contains(&"Adventure"));

        // Verify cast.
        let cast = person::find_cast_for_item(&pool, item.id.clone())
            .await
            .expect("find cast");
        assert!(!cast.is_empty(), "should have cast");

        // Verify crew.
        let crew = person::find_crew_for_item(&pool, item.id)
            .await
            .expect("find crew");
        assert!(!crew.is_empty(), "should have crew");
    }

    #[tokio::test]
    async fn enrich_item_full_persists_movie_no_waste_fields() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let dir = TempDir::new().expect("temp dir");

        let (_lib, item) = setup_library_with_item(
            &handle,
            LibraryType::Movie,
            &dir,
            "No Waste Movie (2022).mkv",
        )
        .await;

        // Pre-seed a needs_review=1 row — `enrich_item_full` must overwrite it
        // AND clear the flag (fresh provider data never needs review).
        let t = test_support::now_secs();
        test_support::insert_media_metadata(
            &handle,
            &media_metadata::NewMediaMetadata::builder()
                .media_item_id(item.id.clone())
                .title("Old Flagged Title".to_owned())
                .provider(Some("stub".to_owned()))
                .needs_review(true)
                .created_at(t)
                .updated_at(t)
                .build()
                .unwrap(),
        )
        .await
        .expect("pre-seed needs-review metadata");

        // A movie record carrying the full no-waste surface: extended columns,
        // remote ids, casts, and a trailer.
        let movie = mariner_providers::ProviderMetadata {
            provider_id: "stub-movie-nowaste".into(),
            title: "No Waste Movie".into(),
            year: Some(2022),
            media_type: ProviderMediaType::Movie,
            runtime: Some(110),
            overview: Some("A film that wastes nothing.".into()),
            poster_url: Some("https://example.com/poster.jpg".into()),
            provider: "stub".into(),
            release_date: Some("2022-06-10".into()),
            vote_average: Some(7.5),
            vote_count: Some(42),
            content_rating: Some("PG-13".into()),
            remote_ids: vec![mariner_providers::ProviderRemoteId {
                source: "imdb".into(),
                id: "tt9999999".into(),
            }],
            status: Some("Released".into()),
            tagline: Some("Leave nothing behind.".into()),
            genres: vec![mariner_providers::ProviderGenre {
                provider_id: Some("28".into()),
                name: "Action".into(),
                remote_ids: vec![],
            }],
            cast: vec![mariner_providers::ProviderCastMember {
                provider_id: Some("42".into()),
                name: "Al Pacino".into(),
                character: Some("The Lead".into()),
                order: Some(0),
                image_url: None,
                remote_ids: vec![],
            }],
            crew: vec![],
            companies: vec![mariner_providers::ProviderCompany {
                name: "Legendary Pictures".into(),
                provider_id: Some("c-7".into()),
                slug: Some("legendary".into()),
            }],
            trailers: vec![mariner_providers::ProviderTrailer {
                name: Some("Trailer".into()),
                url: Some("https://www.youtube.com/watch?v=abc".into()),
                kind: Some("Trailer".into()),
                is_official: Some(true),
                provider_id: Some("vid-1".into()),
                ..Default::default()
            }],
            ..Default::default()
        };

        let stub: Arc<dyn MatchProvider> = Arc::new(StubProvider::with_custom_data(vec![movie]));
        let gateway = Gateway::new().with_match_providers(LibraryType::Movie, vec![stub]);
        let service =
            EnrichmentService::new_for_test(pool.clone(), gateway, EventBus::new(), handle.clone())
                .await;

        let result = service
            .enrich_item_full(item.id.clone())
            .await
            .expect("enrich_item_full should succeed");
        assert_eq!(result.items_written, 1);

        // Extended movie columns persisted on media_metadata (query the new
        // column directly — the core `MediaMetadata` model doesn't carry it yet).
        let meta = media_metadata::find_by_media_item_id(&pool, item.id.clone())
            .await
            .expect("metadata row");
        assert_eq!(meta.title, "No Waste Movie");
        assert!(
            !meta.needs_review,
            "re-enrichment must clear the needs-review flag"
        );
        let status: Option<String> =
            sqlx::query_scalar("SELECT status FROM media_metadata WHERE media_item_id = ?1")
                .bind(item.id.clone())
                .fetch_one(&pool)
                .await
                .expect("status column");
        assert_eq!(status.as_deref(), Some("Released"));

        // Remote int/side-capture → provider_ids.
        let ids = mariner_db::models::provider_id::find_ids_for_entity(
            &pool,
            mariner_db::models::provider_id::ProviderIdEntity::Movie,
            &item.id.to_string(),
        )
        .await
        .expect("provider ids");
        assert!(
            ids.iter()
                .any(|r| r.provider == "stub" && r.provider_key == "stub-movie-nowaste"),
            "canonical provider id recorded"
        );
        assert!(
            ids.iter().any(|r| r.provider == "imdb"),
            "imdb remote id recorded"
        );

        // Trailer persisted into media_item_trailers.
        let trailers: Vec<(String,)> =
            sqlx::query_as("SELECT url FROM media_item_trailers WHERE media_item_id = ?1")
                .bind(item.id.clone())
                .fetch_all(&pool)
                .await
                .expect("trailers");
        assert_eq!(trailers.len(), 1);
        assert_eq!(trailers[0].0, "https://www.youtube.com/watch?v=abc");

        // Genres + cast written like the classic path.
        let genres = genre::find_genres_for_item(&pool, item.id.clone())
            .await
            .expect("genres");
        assert!(!genres.is_empty());

        // Company persisted first-class (companies are no longer dropped).
        let companies =
            mariner_db::models::company::find_companies_for_item(&pool, item.id.clone())
                .await
                .expect("companies");
        assert_eq!(companies.len(), 1);
        assert_eq!(companies[0].name, "Legendary Pictures");
        assert_eq!(companies[0].provider_id.as_deref(), Some("c-7"));
        let company_ids = mariner_db::models::provider_id::find_ids_for_entity(
            &pool,
            mariner_db::models::provider_id::ProviderIdEntity::Company,
            &companies[0].id.to_string(),
        )
        .await
        .expect("company provider ids");
        assert!(
            company_ids
                .iter()
                .any(|r| r.provider == "stub" && r.provider_key == "c-7"),
            "company provider id recorded"
        );

        let cast = person::find_cast_for_item(&pool, item.id)
            .await
            .expect("cast");
        assert!(!cast.is_empty());
    }

    #[tokio::test]
    async fn cast_and_crew_persist_headshot_and_billing_order() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let dir = TempDir::new().expect("temp dir");

        let (_lib, item) =
            setup_library_with_item(&handle, LibraryType::Movie, &dir, "Cast Crew (2020).mkv")
                .await;

        struct CastCrewProvider;
        #[async_trait::async_trait]
        impl MatchProvider for CastCrewProvider {
            fn name(&self) -> &'static str {
                "cast-crew"
            }
            async fn search(
                &self,
                _query: &str,
                _media_type: &LibraryType,
            ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
                Ok(vec![ProviderSearchResult {
                    provider_id: "cast-crew-1".into(),
                    title: "Cast Crew".into(),
                    year: Some(2020),
                    media_type: ProviderMediaType::Movie,
                }])
            }
            async fn fetch_details(
                &self,
                _provider_id: &str,
            ) -> Result<ProviderMetadata, ProviderError> {
                Ok(ProviderMetadata {
                    provider_id: "cast-crew-1".into(),
                    title: "Cast Crew".into(),
                    year: Some(2020),
                    media_type: ProviderMediaType::Movie,
                    runtime: None,
                    overview: None,
                    poster_url: None,
                    provider: "cast-crew".into(),
                    release_date: None,
                    vote_average: None,
                    vote_count: None,
                    content_rating: None,
                    genres: vec![],
                    cast: vec![ProviderCastMember {
                        provider_id: Some("actor-1".into()),
                        name: "Actor One".into(),
                        character: Some("Hero".into()),
                        order: Some(3),
                        image_url: Some("https://img.example/actor.jpg".into()),
                        remote_ids: vec![],
                    }],
                    crew: vec![ProviderCrewMember {
                        provider_id: Some("director-1".into()),
                        name: "Director One".into(),
                        job: "Director".into(),
                        image_url: Some("https://img.example/director.jpg".into()),
                        remote_ids: vec![],
                    }],
                    seasons: vec![],
                    artist_credits: vec![],
                    ..Default::default()
                })
            }
        }

        let gateway = Gateway::new()
            .with_match_providers(LibraryType::Movie, vec![Arc::new(CastCrewProvider)])
            .with_match_providers(LibraryType::Tv, vec![Arc::new(CastCrewProvider)])
            .with_match_providers(LibraryType::Music, vec![Arc::new(CastCrewProvider)]);
        let service =
            EnrichmentService::new_for_test(pool.clone(), gateway, EventBus::new(), handle.clone())
                .await;

        service
            .enrich_item(item.id.clone(), None)
            .await
            .expect("enrichment should succeed");

        let cast = person::find_cast_for_item(&pool, item.id.clone())
            .await
            .expect("find cast");
        assert_eq!(cast.len(), 1, "one cast member persisted");
        assert_eq!(
            cast[0].headshot_url.as_deref(),
            Some("https://img.example/actor.jpg"),
            "cast headshot_url must round-trip"
        );
        assert_eq!(
            cast[0].billing_order,
            Some(3),
            "cast billing_order must round-trip the provider's order"
        );

        let crew = person::find_crew_for_item(&pool, item.id.clone())
            .await
            .expect("find crew");
        assert_eq!(crew.len(), 1, "one crew member persisted");
        assert_eq!(
            crew[0].headshot_url.as_deref(),
            Some("https://img.example/director.jpg"),
            "crew headshot_url must round-trip"
        );

        // ADR-068 people art: every headshotted member gets a `people_images`
        // row — the cache index for the people headshot route.
        let headshot_rows: Vec<(String, String)> =
            sqlx::query_as("SELECT kind, url FROM people_images ORDER BY url")
                .fetch_all(&pool)
                .await
                .expect("people_images rows");
        assert_eq!(
            headshot_rows,
            vec![
                (
                    "headshot".to_owned(),
                    "https://img.example/actor.jpg".to_owned()
                ),
                (
                    "headshot".to_owned(),
                    "https://img.example/director.jpg".to_owned()
                ),
            ],
            "cast + crew headshots must both land as people_images rows"
        );

        // Re-running enrichment reuses the same people (provider-id reconcile)
        // and must stay idempotent — no duplicate headshot rows.
        service
            .enrich_item(item.id.clone(), None)
            .await
            .expect("re-enrich");
        let again: Vec<(String, String)> =
            sqlx::query_as("SELECT kind, url FROM people_images ORDER BY url")
                .fetch_all(&pool)
                .await
                .expect("people_images rows after re-enrich");
        assert_eq!(
            again, headshot_rows,
            "re-enrichment must not duplicate headshot rows"
        );

        // A person whose headshot is missing (pre-people-image-table rows)
        // is healed on re-enrichment: the people fast-path column AND the
        // cache row are both restored.
        let person_id = cast[0].person_id.clone();
        handle
            .update(
                WritePriority::Low,
                TableName::People,
                vec!["headshot_url", "updated_at"],
                vec![
                    SqlValue::null(),
                    SqlValue::integer(test_support::now_secs()),
                ],
                vec!["id"],
                vec![SqlValue::text(person_id.to_string())],
            )
            .await
            .expect("clear person headshot column");
        handle
            .delete(
                WritePriority::Low,
                TableName::PeopleImages,
                vec!["person_id"],
                vec![SqlValue::text(person_id.to_string())],
            )
            .await
            .expect("clear person headshot row");
        service
            .enrich_item(item.id.clone(), None)
            .await
            .expect("re-enrich after heal");
        let healed = person::find_by_id(&pool, person_id.clone())
            .await
            .expect("find person");
        assert_eq!(
            healed.headshot_url.as_deref(),
            Some("https://img.example/actor.jpg"),
            "re-enrichment must restore the headshot fast-path column"
        );
        let healed_rows: Vec<(String, String)> =
            sqlx::query_as("SELECT kind, url FROM people_images WHERE person_id = ?1 ORDER BY url")
                .bind(person_id.as_str())
                .fetch_all(&pool)
                .await
                .expect("healed headshot rows");
        assert_eq!(
            healed_rows,
            vec![(
                "headshot".to_owned(),
                "https://img.example/actor.jpg".to_owned()
            )],
            "re-enrichment must restore the people_images row"
        );
    }

    /// A provider that returns a single movie with one cast member + a genre,
    /// all carrying the given person/genre provider ids and person remote ids.
    struct ScriptedProvider {
        title: &'static str,
        provider: &'static str,
        movie_key: &'static str,
        person_key: &'static str,
        person_name: &'static str,
        person_remotes: Vec<mariner_providers::ProviderRemoteId>,
    }
    #[async_trait::async_trait]
    impl MatchProvider for ScriptedProvider {
        fn name(&self) -> &'static str {
            self.provider
        }
        async fn search(
            &self,
            _query: &str,
            _media_type: &LibraryType,
        ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
            Ok(vec![ProviderSearchResult {
                provider_id: self.movie_key.into(),
                title: self.title.into(),
                year: Some(2021),
                media_type: ProviderMediaType::Movie,
            }])
        }
        async fn fetch_details(
            &self,
            _provider_id: &str,
        ) -> Result<ProviderMetadata, ProviderError> {
            Ok(ProviderMetadata {
                provider_id: self.movie_key.into(),
                title: self.title.into(),
                year: Some(2021),
                media_type: ProviderMediaType::Movie,
                provider: self.provider.into(),
                cast: vec![ProviderCastMember {
                    provider_id: Some(self.person_key.into()),
                    name: self.person_name.into(),
                    character: Some("Lead".into()),
                    order: Some(0),
                    image_url: None,
                    remote_ids: self.person_remotes.clone(),
                }],
                genres: vec![mariner_providers::ProviderGenre {
                    provider_id: Some("g".into()),
                    name: "Drama".into(),
                    remote_ids: vec![],
                }],
                ..Default::default()
            })
        }
    }

    #[tokio::test]
    async fn reconcile_people_by_shared_imdb_id_collapses_across_providers() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let dir = TempDir::new().expect("temp dir");

        // Movie from provider A: "Al Pacino" with tmdb-own id + imdb tt1.
        let (lib, item_a) =
            setup_library_with_item(&handle, LibraryType::Movie, &dir, "Movie A (2021).mkv").await;
        // A SECOND movie in the SAME library (avoids a duplicate library name),
        // enriched by a DIFFERENT provider: a different spelling "Al Pacino Jr.",
        // a different provider person id, but the SAME imdb tt1.
        let item_b = {
            let t = test_support::now_secs();
            let path_str = dir.path().join("Movie B (2022).mkv");
            std::fs::write(&path_str, b"test content").expect("write");
            let meta = std::fs::metadata(&path_str).expect("meta");
            media_item::insert(
                &handle,
                &models::NewMediaItem::builder()
                    .library_id(lib.id.clone())
                    .path(path_str.to_string_lossy().to_string())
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
            .expect("insert item B")
            .id
        };

        let prov_a = Arc::new(ScriptedProvider {
            title: "Movie A",
            provider: "provA",
            movie_key: "movie-a",
            person_key: "pa-123",
            person_name: "Al Pacino",
            person_remotes: vec![mariner_providers::ProviderRemoteId {
                source: "imdb".into(),
                id: "tt11111".into(),
            }],
        }) as Arc<dyn MatchProvider>;
        let prov_b = Arc::new(ScriptedProvider {
            title: "Movie B",
            provider: "provB",
            movie_key: "movie-b",
            person_key: "pb-456",
            person_name: "Al Pacino Jr.",
            person_remotes: vec![mariner_providers::ProviderRemoteId {
                source: "imdb".into(),
                id: "tt11111".into(),
            }],
        }) as Arc<dyn MatchProvider>;

        // Force Movie A through provA and Movie B through provB by using two
        // single-provider gateways.
        let gateway_a =
            Gateway::new().with_match_providers(LibraryType::Movie, vec![prov_a.clone()]);
        let service_a = EnrichmentService::new_for_test(
            pool.clone(),
            gateway_a,
            EventBus::new(),
            handle.clone(),
        )
        .await;
        service_a
            .enrich_item(item_a.id.clone(), None)
            .await
            .expect("enrich A via provA");

        let gateway_b = Gateway::new().with_match_providers(LibraryType::Movie, vec![prov_b]);
        let service_b = EnrichmentService::new_for_test(
            pool.clone(),
            gateway_b,
            EventBus::new(),
            handle.clone(),
        )
        .await;
        service_b
            .enrich_item(item_b.clone(), None)
            .await
            .expect("enrich B via provB");

        // Both cast credits must point at the SAME single person row, even
        // though the names differ — reconciled by the shared imdb tt11111.
        let cast_a = person::find_cast_for_item(&pool, item_a.id.clone())
            .await
            .expect("cast A");
        let cast_b = person::find_cast_for_item(&pool, item_b.clone())
            .await
            .expect("cast B");
        assert_eq!(cast_a.len(), 1);
        assert_eq!(cast_b.len(), 1);
        assert_eq!(
            cast_a[0].person_id, cast_b[0].person_id,
            "cross-provider IMDb id must collapse the two spellings to one person"
        );

        // The registry holds BOTH providers' person ids for the same row.
        let pa = mariner_db::models::provider_id::find_entity_ids_by_key(
            &pool,
            mariner_db::models::provider_id::ProviderIdEntity::Person,
            "provA",
            "pa-123",
        )
        .await
        .expect("pa row");
        let pb = mariner_db::models::provider_id::find_entity_ids_by_key(
            &pool,
            mariner_db::models::provider_id::ProviderIdEntity::Person,
            "provB",
            "pb-456",
        )
        .await
        .expect("pb row");
        assert_eq!(pa, vec![cast_a[0].person_id.to_string()]);
        assert_eq!(pb, vec![cast_b[0].person_id.to_string()]);
    }

    #[tokio::test]
    async fn already_enriched_item_is_skipped() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let dir = TempDir::new().expect("temp dir");

        let (_lib, item) =
            setup_library_with_item(&handle, LibraryType::Movie, &dir, "Inception (2010).mkv")
                .await;

        // Pre-populate metadata with needs_review=false.
        test_support::upsert_media_metadata(
            &db.handle,
            &db.pool,
            UpsertMetadata {
                media_item_id: item.id,
                metadata: &StubProvider::new()
                    .fetch_details("stub-movie-inception")
                    .await
                    .unwrap(),
                needs_review: false,
            },
        )
        .await
        .expect("upsert");

        // Enrich the library — should skip this item.
        let service = enrichment_service(pool.clone(), handle.clone()).await;
        let report = service
            .enrich_library(_lib.id, Arc::new(AtomicBool::new(false)))
            .await
            .expect("enrich library");

        assert_eq!(
            report.items_skipped, 0,
            "should not count as skipped (already enriched is pre-filtered)"
        );
        assert_eq!(
            report.items_enriched, 0,
            "already enriched item should not be re-enriched"
        );
    }

    #[tokio::test]
    async fn tv_falls_back_to_tmdb_when_tvdb_has_no_match() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let dir = TempDir::new().expect("temp dir");

        let (_lib, item) =
            setup_library_with_item(&handle, LibraryType::Tv, &dir, "Show.Name.S01E02.mkv").await;

        // Primary provider returns NotFound.
        struct NotFoundProvider;
        #[async_trait::async_trait]
        impl MatchProvider for NotFoundProvider {
            fn name(&self) -> &'static str {
                "not_found"
            }
            async fn search(
                &self,
                query: &str,
                _media_type: &LibraryType,
            ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
                Err(ProviderError::NotFound(query.to_string()))
            }
            async fn fetch_details(
                &self,
                _provider_id: &str,
            ) -> Result<ProviderMetadata, ProviderError> {
                unreachable!()
            }
        }

        // Fallback provider that has the match.
        struct FallbackOkProvider;
        #[async_trait::async_trait]
        impl MatchProvider for FallbackOkProvider {
            fn name(&self) -> &'static str {
                "fallback_ok"
            }
            async fn search(
                &self,
                _query: &str,
                _media_type: &LibraryType,
            ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
                Ok(vec![ProviderSearchResult {
                    provider_id: "tmdb-tv-test".into(),
                    title: "Show Name".into(),
                    year: Some(2020),
                    media_type: ProviderMediaType::Tv,
                }])
            }
            async fn fetch_details(
                &self,
                _provider_id: &str,
            ) -> Result<ProviderMetadata, ProviderError> {
                Ok(ProviderMetadata {
                    provider_id: "tmdb-tv-test".into(),
                    title: "Show Name".into(),
                    year: Some(2020),
                    media_type: ProviderMediaType::Tv,
                    runtime: None,
                    overview: None,
                    poster_url: None,
                    provider: "tmdb".into(),
                    release_date: None,
                    vote_average: None,
                    vote_count: None,
                    content_rating: None,
                    genres: vec![],
                    cast: vec![],
                    crew: vec![],
                    seasons: vec![],
                    artist_credits: vec![],
                    ..Default::default()
                })
            }
        }

        let gateway = Gateway::new()
            .with_match_providers(LibraryType::Movie, vec![Arc::new(NotFoundProvider)])
            .with_match_providers(
                LibraryType::Tv,
                vec![
                    Arc::new(NotFoundProvider),   // TVDb → NotFound
                    Arc::new(FallbackOkProvider), // TMDb fallback → success
                ],
            )
            .with_match_providers(LibraryType::Music, vec![Arc::new(NotFoundProvider)]);
        let service =
            EnrichmentService::new_for_test(pool.clone(), gateway, EventBus::new(), handle.clone())
                .await;

        let result = service.enrich_item(item.id.clone(), None).await;
        assert!(result.is_ok(), "fallback to TMDb should succeed");

        let meta = media_metadata::find_by_media_item_id(&pool, item.id)
            .await
            .expect("metadata should exist after fallback");
        assert_eq!(meta.title, "Show Name");
    }

    #[tokio::test]
    async fn music_enrichment_respects_rate_limit() {
        use std::time::Duration;

        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let dir = TempDir::new().expect("temp dir");

        let t = test_support::now_secs();
        let lib = test_support::seed_library(&handle, "test-music", LibraryType::Music, "").await;

        // Provider with a 1s delay in fetch_details — simulates MusicBrainz pacing.
        struct PacedProvider {
            call_count: AtomicUsize,
        }
        #[async_trait::async_trait]
        impl MatchProvider for PacedProvider {
            fn name(&self) -> &'static str {
                "paced"
            }
            async fn search(
                &self,
                _query: &str,
                _media_type: &LibraryType,
            ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
                Ok(vec![ProviderSearchResult {
                    provider_id: "mb-paced-test".into(),
                    title: "Test Album".into(),
                    year: Some(2020),
                    media_type: ProviderMediaType::Music,
                }])
            }
            async fn fetch_details(
                &self,
                _provider_id: &str,
            ) -> Result<ProviderMetadata, ProviderError> {
                self.call_count.fetch_add(1, Ordering::SeqCst);
                tokio::time::sleep(Duration::from_secs(1)).await;
                Ok(ProviderMetadata {
                    provider_id: "mb-paced-test".into(),
                    title: "Test Album".into(),
                    year: Some(2020),
                    media_type: ProviderMediaType::Music,
                    runtime: None,
                    overview: None,
                    poster_url: None,
                    provider: "musicbrainz".into(),
                    release_date: None,
                    vote_average: None,
                    vote_count: None,
                    content_rating: None,
                    genres: vec![],
                    cast: vec![],
                    crew: vec![],
                    seasons: vec![],
                    artist_credits: vec![],
                    ..Default::default()
                })
            }
        }

        let paced = Arc::new(PacedProvider {
            call_count: AtomicUsize::new(0),
        });

        // Create two items.
        let mut item_ids = Vec::new();
        for i in 1..=2 {
            let file_path = dir.path().join(format!("track{:02}.mp3", i));
            std::fs::write(&file_path, b"test").expect("write");
            let meta = std::fs::metadata(&file_path).expect("metadata");
            let item = media_item::insert(
                &handle,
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
            .expect("insert item");
            item_ids.push(item.id);
        }

        let gateway = Gateway::new()
            .with_match_providers(LibraryType::Movie, vec![paced.clone()])
            .with_match_providers(LibraryType::Tv, vec![paced.clone(), paced.clone()])
            .with_match_providers(LibraryType::Music, vec![paced.clone()]);
        let service =
            EnrichmentService::new_for_test(pool.clone(), gateway, EventBus::new(), handle.clone())
                .await;

        let s1 = service.clone();
        let s2 = service.clone();
        let id1 = item_ids[0].clone();
        let id2 = item_ids[1].clone();

        let start = Instant::now();

        // Fire two concurrent enrichments — the semaphore (concurrency=1)
        // should serialize them, so elapsed time ≥ 2 × 1s.
        let (r1, r2) = tokio::join!(s1.enrich_item(id1, None), s2.enrich_item(id2, None));

        let elapsed = start.elapsed();

        r1.expect("first enrichment should succeed");
        r2.expect("second enrichment should succeed");

        assert_eq!(
            paced.call_count.load(Ordering::SeqCst),
            2,
            "both items should be enriched"
        );

        assert!(
            elapsed >= Duration::from_millis(1900),
            "two concurrent 1s requests through semaphore(1) should take ≥ 1.9s, took {:?}",
            elapsed
        );
    }

    // ---- Provider precedence tests ----

    #[tokio::test]
    async fn movie_uses_tmdb_only() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let dir = TempDir::new().expect("temp dir");

        let (_lib, item) =
            setup_library_with_item(&handle, LibraryType::Movie, &dir, "Inception (2010).mkv")
                .await;

        // A provider that panics if called — proves it's never reached.
        struct PanicProvider;
        #[async_trait::async_trait]
        impl MatchProvider for PanicProvider {
            fn name(&self) -> &'static str {
                "panic"
            }
            async fn search(
                &self,
                _query: &str,
                _media_type: &LibraryType,
            ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
                panic!("TVDb/TvFallback/Music provider should not be called for movie enrichment");
            }
            async fn fetch_details(
                &self,
                _provider_id: &str,
            ) -> Result<ProviderMetadata, ProviderError> {
                unreachable!()
            }
        }

        let gateway = Gateway::new()
            .with_match_providers(LibraryType::Movie, vec![stub_provider()]) // movie → TMDb (stub)
            .with_match_providers(
                LibraryType::Tv,
                vec![
                    Arc::new(PanicProvider), // TV primary
                    Arc::new(PanicProvider), // TV fallback
                ],
            )
            .with_match_providers(LibraryType::Music, vec![Arc::new(PanicProvider)]); // music
        let service =
            EnrichmentService::new_for_test(pool.clone(), gateway, EventBus::new(), handle.clone())
                .await;

        let result = service.enrich_item(item.id, None).await;
        assert!(
            result.is_ok(),
            "movie enrichment should succeed: {:?}",
            result.err()
        );
    }

    #[tokio::test]
    async fn tv_uses_tvdb_first_when_match_found() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let dir = TempDir::new().expect("temp dir");

        let (_lib, item) =
            setup_library_with_item(&handle, LibraryType::Tv, &dir, "Show.Name.S01E02.mkv").await;

        // TV primary has the match, fallback should never be called.
        struct PrimaryOkProvider;
        #[async_trait::async_trait]
        impl MatchProvider for PrimaryOkProvider {
            fn name(&self) -> &'static str {
                "primary_ok"
            }
            async fn search(
                &self,
                _query: &str,
                _media_type: &LibraryType,
            ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
                Ok(vec![ProviderSearchResult {
                    provider_id: "tvdb-tv-test".into(),
                    title: "Show Name".into(),
                    year: Some(2020),
                    media_type: ProviderMediaType::Tv,
                }])
            }
            async fn fetch_details(
                &self,
                _provider_id: &str,
            ) -> Result<ProviderMetadata, ProviderError> {
                Ok(ProviderMetadata {
                    provider_id: "tvdb-tv-test".into(),
                    title: "Show Name".into(),
                    year: Some(2020),
                    media_type: ProviderMediaType::Tv,
                    runtime: None,
                    overview: None,
                    poster_url: None,
                    provider: "tvdb".into(),
                    release_date: None,
                    vote_average: None,
                    vote_count: None,
                    content_rating: None,
                    genres: vec![],
                    cast: vec![],
                    crew: vec![],
                    seasons: vec![],
                    artist_credits: vec![],
                    ..Default::default()
                })
            }
        }

        struct PanicFallbackProvider;
        #[async_trait::async_trait]
        impl MatchProvider for PanicFallbackProvider {
            fn name(&self) -> &'static str {
                "panic_fallback"
            }
            async fn search(
                &self,
                _query: &str,
                _media_type: &LibraryType,
            ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
                panic!("TMDb fallback should not be called when TVDb succeeds");
            }
            async fn fetch_details(
                &self,
                _provider_id: &str,
            ) -> Result<ProviderMetadata, ProviderError> {
                unreachable!()
            }
        }

        let gateway = Gateway::new()
            .with_match_providers(LibraryType::Movie, vec![stub_provider()])
            .with_match_providers(
                LibraryType::Tv,
                vec![
                    Arc::new(PrimaryOkProvider),     // TVDb → match
                    Arc::new(PanicFallbackProvider), // TMDb fallback (should not be called)
                ],
            )
            .with_match_providers(LibraryType::Music, vec![stub_provider()]);
        let service =
            EnrichmentService::new_for_test(pool.clone(), gateway, EventBus::new(), handle.clone())
                .await;

        let result = service.enrich_item(item.id, None).await;
        assert!(
            result.is_ok(),
            "TV enrichment via TVDb should succeed: {:?}",
            result.err()
        );
    }

    #[tokio::test]
    async fn needs_review_item_is_re_enriched() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let dir = TempDir::new().expect("temp dir");

        let (_lib, item) =
            setup_library_with_item(&handle, LibraryType::Movie, &dir, "Inception (2010).mkv")
                .await;

        // Pre-populate with needs_review=true.
        test_support::upsert_media_metadata(
            &db.handle,
            &db.pool,
            UpsertMetadata {
                media_item_id: item.id.clone(),
                metadata: &StubProvider::new()
                    .fetch_details("stub-movie-inception")
                    .await
                    .unwrap(),
                needs_review: true,
            },
        )
        .await
        .expect("upsert");

        // Re-run enrichment — should NOT skip the item.
        let service = enrichment_service(pool.clone(), handle.clone()).await;
        service
            .enrich_item(item.id.clone(), None)
            .await
            .expect("re-enrichment should succeed");

        // Verify the metadata was overwritten (new provider write).
        // The stub returns the same data, so the title should still be the same.
        let meta = media_metadata::find_by_media_item_id(&pool, item.id)
            .await
            .expect("metadata should exist");
        // After re-enrichment, the needs_review should be false (single result, no ambiguity).
        assert!(
            !meta.needs_review,
            "re-enriched item should no longer be flagged needs_review"
        );
    }

    #[tokio::test]
    async fn tv_fallback_does_not_trigger_on_provider_failure() {
        // TV fallback (TVDb→TMDb) should only activate on NotFound/empty results,
        // NOT on ProviderFailure (network error) or RateLimited. This negative
        // test proves the code doesn't silently retry on transient errors.
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let dir = TempDir::new().expect("temp dir");

        let (_lib, item) =
            setup_library_with_item(&handle, LibraryType::Tv, &dir, "Show.Name.S01E02.mkv").await;

        // TVDb returns ProviderFailure — should propagate, not fall back.
        struct FailingPrimaryProvider;
        #[async_trait::async_trait]
        impl MatchProvider for FailingPrimaryProvider {
            fn name(&self) -> &'static str {
                "failing_primary"
            }
            async fn search(
                &self,
                _query: &str,
                _media_type: &LibraryType,
            ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
                Err(ProviderError::ProviderFailure("network error".into()))
            }
            async fn fetch_details(
                &self,
                _provider_id: &str,
            ) -> Result<ProviderMetadata, ProviderError> {
                unreachable!()
            }
        }

        // Fallback panics if called — proves it's never reached.
        struct PanicFallbackProvider;
        #[async_trait::async_trait]
        impl MatchProvider for PanicFallbackProvider {
            fn name(&self) -> &'static str {
                "panic_fallback"
            }
            async fn search(
                &self,
                _query: &str,
                _media_type: &LibraryType,
            ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
                panic!("TMDb fallback should NOT be called on ProviderFailure");
            }
            async fn fetch_details(
                &self,
                _provider_id: &str,
            ) -> Result<ProviderMetadata, ProviderError> {
                unreachable!()
            }
        }

        let gateway = Gateway::new()
            .with_match_providers(LibraryType::Movie, vec![stub_provider()])
            .with_match_providers(
                LibraryType::Tv,
                vec![
                    Arc::new(FailingPrimaryProvider), // TVDb → Fails
                    Arc::new(PanicFallbackProvider),  // TMDb (should NOT be reached)
                ],
            )
            .with_match_providers(LibraryType::Music, vec![stub_provider()]);
        let service =
            EnrichmentService::new_for_test(pool.clone(), gateway, EventBus::new(), handle.clone())
                .await;

        let result = service.enrich_item(item.id.clone(), None).await;
        assert!(
            result.is_err(),
            "tv enrichment should fail when primary provider errors"
        );
        // Verify it's the ProviderFailure, not a fallback NotFound.
        match result.unwrap_err() {
            EnrichmentError::Gateway(GatewayError::Aborted(_)) => {
                // Gateway correctly aborted on ProviderFailure — test passes.
            }
            other => panic!("expected Gateway(Aborted), got: {other:?}"),
        }
    }

    #[tokio::test]
    async fn provider_failure_writes_filename_title_fallback_but_still_fails() {
        // A failed item must not be left bare: a `media_metadata` row with the
        // parsed filename title (provider "fallback") is written even though the
        // enrichment is still reported as a failure.
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let dir = TempDir::new().expect("temp dir");

        let (_lib, item) =
            setup_library_with_item(&handle, LibraryType::Movie, &dir, "Inception (2010).mkv")
                .await;

        struct FailingProvider;
        #[async_trait::async_trait]
        impl MatchProvider for FailingProvider {
            fn name(&self) -> &'static str {
                "failing"
            }
            async fn search(
                &self,
                _query: &str,
                _media_type: &LibraryType,
            ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
                Err(ProviderError::ProviderFailure("down".into()))
            }
            async fn fetch_details(
                &self,
                _provider_id: &str,
            ) -> Result<ProviderMetadata, ProviderError> {
                unreachable!()
            }
        }

        let gateway = Gateway::new()
            .with_match_providers(LibraryType::Movie, vec![Arc::new(FailingProvider)])
            .with_match_providers(LibraryType::Tv, vec![stub_provider()])
            .with_match_providers(LibraryType::Music, vec![stub_provider()]);
        let service =
            EnrichmentService::new_for_test(pool.clone(), gateway, EventBus::new(), handle.clone())
                .await;

        // Still reported as a failure.
        let result = service.enrich_item(item.id.clone(), None).await;
        assert!(result.is_err(), "provider failure must still be an error");

        // But a fallback title row now exists.
        let meta = media_metadata::find_by_media_item_id(&pool, item.id)
            .await
            .expect("fallback metadata row should be written");
        assert_eq!(meta.provider.as_deref(), Some("fallback"));
        assert!(
            !meta.title.is_empty(),
            "fallback title must not be empty (parsed filename title)"
        );
        assert!(
            !meta.needs_review,
            "fallback must not be flagged needs_review"
        );
        assert!(
            !meta.needs_review,
            "fallback must not be flagged needs_review"
        );
    }

    #[tokio::test]
    async fn enrich_library_cancellation_stops_early() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let dir = TempDir::new().expect("temp dir");

        let t = test_support::now_secs();
        let lib = test_support::seed_library(&handle, "test-cancel", LibraryType::Movie, "").await;

        // Insert three items under the same library.
        for i in 1..=3 {
            let file_path = dir.path().join(format!("Movie{}.mkv", i));
            std::fs::write(&file_path, b"test").expect("write");
            let meta = std::fs::metadata(&file_path).expect("metadata");
            media_item::insert(
                &handle,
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
            .expect("insert item");
        }

        let service = enrichment_service(pool.clone(), handle.clone()).await;

        // Set cancel = true before starting — the loop must break
        // immediately on the first iteration without enriching anything.
        let cancel = Arc::new(AtomicBool::new(true));
        let report = service
            .enrich_library(lib.id, cancel)
            .await
            .expect("enrich_library should complete without error");

        assert!(report.items_processed > 0, "should have items to process");
        assert_eq!(
            report.items_enriched, 0,
            "no items should be enriched when cancelled"
        );
        assert_eq!(report.items_failed, 0, "cancellation is not a failure");
    }

    // ---- Parental controls ----

    #[tokio::test]
    async fn enrich_item_rejects_restricted_items() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let dir = TempDir::new().expect("temp dir");
        let (_lib, item) =
            setup_library_with_item(&handle, LibraryType::Movie, &dir, "Inception (2010).mkv")
                .await;

        // Give the item an R rating.
        test_support::insert_media_metadata(
            &db.handle,
            &models::NewMediaMetadata::builder()
                .media_item_id(item.id.clone())
                .title("Inception".to_owned())
                .content_rating(Some("R".to_owned()))
                .created_at(test_support::now_secs())
                .updated_at(test_support::now_secs())
                .build()
                .expect("valid NewMediaMetadata"),
        )
        .await
        .expect("insert metadata");

        let service = enrichment_service(pool.clone(), handle.clone()).await;
        let restriction = crate::parental::ContentRestriction::from_max_rating("PG-13");

        let err = service
            .enrich_item(item.id.clone(), Some(&restriction))
            .await
            .expect_err("restricted item must be rejected before any network work");
        assert!(
            matches!(
                err,
                EnrichmentError::Repository(ModelError::MediaItemNotFound(_))
            ),
            "expected MediaItemNotFound, got {err:?}"
        );

        // Without a restriction the same call enriches normally.
        service
            .enrich_item(item.id, None)
            .await
            .expect("unrestricted enrichment should succeed");
    }

    // ---- Enrichment concurrency configuration tests ----

    /// Helper: build a minimal ProviderMetadata with the given provider name.
    fn stub_meta(provider_name: &str) -> ProviderMetadata {
        ProviderMetadata {
            provider_id: format!("{provider_name}-1"),
            title: "Test Title".into(),
            year: Some(2020),
            media_type: ProviderMediaType::Movie,
            runtime: None,
            overview: None,
            poster_url: None,
            provider: provider_name.into(),
            release_date: None,
            vote_average: None,
            vote_count: None,
            content_rating: None,
            genres: vec![],
            cast: vec![],
            crew: vec![],
            seasons: vec![],
            artist_credits: vec![],
            ..Default::default()
        }
    }

    /// Verify that `with_max_concurrent` parallelises concurrent
    /// `enrich_item` callers. With max_concurrent=3 and a provider
    /// taking 500ms per fetch, three concurrent `enrich_item` calls
    /// should complete in < 1.5s (serial would be ≥ 1.5s).
    #[tokio::test]
    async fn enrichment_concurrency_parallelises_within_timing_budget() {
        use std::sync::atomic::AtomicUsize;
        use std::sync::atomic::Ordering;
        use std::time::Duration;
        use std::time::Instant;

        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let dir = TempDir::new().expect("temp dir");
        let lib =
            test_support::seed_library(&handle, "concurrent-lib", LibraryType::Movie, "").await;

        // Slow provider that takes 500ms per fetch_details.
        struct SlowProvider {
            call_count: AtomicUsize,
        }
        #[async_trait::async_trait]
        impl MatchProvider for SlowProvider {
            fn name(&self) -> &'static str {
                "slow"
            }
            async fn search(
                &self,
                _query: &str,
                _media_type: &LibraryType,
            ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
                Ok(vec![ProviderSearchResult {
                    provider_id: "slow-1".into(),
                    title: "Slow Movie".into(),
                    year: Some(2020),
                    media_type: ProviderMediaType::Movie,
                }])
            }
            async fn fetch_details(
                &self,
                _provider_id: &str,
            ) -> Result<ProviderMetadata, ProviderError> {
                self.call_count.fetch_add(1, Ordering::SeqCst);
                tokio::time::sleep(Duration::from_millis(500)).await;
                Ok(stub_meta("slow"))
            }
        }

        let slow_provider = Arc::new(SlowProvider {
            call_count: AtomicUsize::new(0),
        });
        let slow: Arc<dyn MatchProvider> = slow_provider.clone();

        // Seed 3 items.
        let mut item_ids = Vec::new();
        for i in 0..3 {
            let filename = format!("Movie {i} (2020).mkv");
            let path = dir.path().join(&filename);
            std::fs::write(&path, b"dummy content").unwrap();
            let item = test_support::seed_media_item(&handle, &lib.id, filename.as_str()).await;
            item_ids.push(item.id);
        }

        let gateway = Gateway::new()
            .with_match_providers(LibraryType::Movie, vec![slow.clone()])
            .with_match_providers(LibraryType::Tv, vec![slow.clone(), slow.clone()])
            .with_match_providers(LibraryType::Music, vec![slow.clone()]);
        let service =
            EnrichmentService::new_for_test(pool.clone(), gateway, EventBus::new(), handle.clone())
                .await
                .with_max_concurrent(3);

        let start = Instant::now();
        let (r1, r2, r3) = tokio::join!(
            service.enrich_item(item_ids[0].clone(), None),
            service.enrich_item(item_ids[1].clone(), None),
            service.enrich_item(item_ids[2].clone(), None),
        );
        let elapsed = start.elapsed();

        r1.expect("enrich_item 1 should succeed");
        r2.expect("enrich_item 2 should succeed");
        r3.expect("enrich_item 3 should succeed");

        assert_eq!(
            slow_provider.call_count.load(Ordering::SeqCst),
            3,
            "all 3 items should be enriched"
        );
        // With 3 concurrent and 500ms per item, parallel should complete in ~500ms.
        // Serial would be 3 × 500ms = 1.5s. Allow generous margin.
        assert!(
            elapsed < Duration::from_millis(1500),
            "3 items at 500ms each with max_concurrent=3 should finish in < 1.5s, took {:?}",
            elapsed
        );
    }

    /// Verify that `with_per_item_timeout` takes effect — a slow provider
    /// that exceeds the timeout is marked failed, but the loop continues.
    #[tokio::test]
    async fn per_item_timeout_marks_slow_item_as_failed() {
        use std::time::Duration;

        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let dir = TempDir::new().expect("temp dir");
        let lib = test_support::seed_library(&handle, "timeout-lib", LibraryType::Movie, "").await;

        // Provider that takes 5s per fetch_details — way over a 1s timeout.
        struct HangProvider;
        #[async_trait::async_trait]
        impl MatchProvider for HangProvider {
            fn name(&self) -> &'static str {
                "hang"
            }
            async fn search(
                &self,
                _query: &str,
                _media_type: &LibraryType,
            ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
                Ok(vec![ProviderSearchResult {
                    provider_id: "hang-1".into(),
                    title: "Slow Movie".into(),
                    year: Some(2020),
                    media_type: ProviderMediaType::Movie,
                }])
            }
            async fn fetch_details(
                &self,
                _provider_id: &str,
            ) -> Result<ProviderMetadata, ProviderError> {
                tokio::time::sleep(Duration::from_secs(5)).await;
                Ok(stub_meta("hang"))
            }
        }

        let hang: Arc<dyn MatchProvider> = Arc::new(HangProvider);

        // Seed 1 item.
        let path = dir.path().join("Timeout Movie (2020).mkv");
        std::fs::write(&path, b"dummy content").unwrap();
        test_support::seed_media_item(&handle, &lib.id, "Timeout Movie (2020).mkv").await;

        let gateway = Gateway::new()
            .with_match_providers(LibraryType::Movie, vec![hang.clone()])
            .with_match_providers(LibraryType::Tv, vec![hang.clone(), hang.clone()])
            .with_match_providers(LibraryType::Music, vec![hang.clone()]);
        let service =
            EnrichmentService::new_for_test(pool.clone(), gateway, EventBus::new(), handle.clone())
                .await
                .with_per_item_timeout(1); // 1s timeout

        let start = std::time::Instant::now();
        let report = service
            .enrich_library(lib.id, Arc::new(AtomicBool::new(false)))
            .await
            .expect("enrich_library should complete");
        let elapsed = start.elapsed();

        assert_eq!(report.items_failed, 1, "item should be marked failed");
        assert_eq!(report.failures.len(), 1, "one failure record");
        assert!(
            report.failures[0].reason.contains("timed out"),
            "failure reason should mention timeout, got: {}",
            report.failures[0].reason
        );
        // The loop should return quickly — the timeout kills at 1s, not 5s.
        assert!(
            elapsed < Duration::from_secs(3),
            "timeout should cut off before the 5s provider finishes, took {:?}",
            elapsed
        );
    }

    /// Integration test: spawn a pool, enqueue items, verify workers
    /// process them asynchronously. Covers the full production path
    /// (walk → enqueue → pool workers → enriched items).
    #[tokio::test]
    async fn worker_pool_processes_enqueued_items() {
        use std::time::Duration;

        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let dir = TempDir::new().expect("temp dir");
        let lib =
            test_support::seed_library(&handle, "pool-test-lib", LibraryType::Movie, "").await;

        // Provider that succeeds immediately.
        struct QuickProvider;
        #[async_trait::async_trait]
        impl MatchProvider for QuickProvider {
            fn name(&self) -> &'static str {
                "quick"
            }
            async fn search(
                &self,
                _query: &str,
                _media_type: &LibraryType,
            ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
                Ok(vec![ProviderSearchResult {
                    provider_id: "quick-1".into(),
                    title: "Quick Movie".into(),
                    year: Some(2020),
                    media_type: ProviderMediaType::Movie,
                }])
            }
            async fn fetch_details(
                &self,
                _provider_id: &str,
            ) -> Result<ProviderMetadata, ProviderError> {
                Ok(stub_meta("quick"))
            }
        }

        let quick: Arc<dyn MatchProvider> = Arc::new(QuickProvider);

        // Seed 3 items.
        let mut item_ids = Vec::new();
        for i in 0..3 {
            let filename = format!("Movie {i} (2020).mkv");
            let path = dir.path().join(&filename);
            std::fs::write(&path, b"dummy content").unwrap();
            let item = test_support::seed_media_item(&handle, &lib.id, filename.as_str()).await;
            item_ids.push(item.id);
        }

        let gateway = Gateway::new()
            .with_match_providers(LibraryType::Movie, vec![quick.clone()])
            .with_match_providers(LibraryType::Tv, vec![quick.clone(), quick.clone()])
            .with_match_providers(LibraryType::Music, vec![quick.clone()]);
        let service =
            EnrichmentService::new_for_test(pool.clone(), gateway, EventBus::new(), handle.clone())
                .await
                .with_max_concurrent(2);

        // Spawn the pool — production path.
        let worker_pool = service.clone().spawn_pool();

        // Enqueue tasks — what the orchestrator does after the walk.
        let tasks: Vec<EnrichmentTask> = item_ids
            .iter()
            .map(|id| EnrichmentTask::Item {
                item_id: id.clone(),
                library_id: lib.id.clone(),
                path: String::new(),
                mtime: 0,
                generation: 0,
            })
            .collect();
        worker_pool
            .enqueue(tasks)
            .await
            .expect("enqueue item tasks");

        // Poll until all items are enriched (with timeout).
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let mut enriched = 0usize;
            for id in &item_ids {
                if media_metadata::find_optional_by_media_item_id(&pool, id.clone())
                    .await
                    .ok()
                    .flatten()
                    .is_some()
                {
                    enriched += 1;
                }
            }
            if enriched == 3 {
                break;
            }
            if tokio::time::Instant::now() > deadline {
                panic!("workers did not enrich all items within 5s: {enriched}/3 enriched");
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        // All items should now have metadata.
        for id in &item_ids {
            let meta = media_metadata::find_optional_by_media_item_id(&pool, id.clone())
                .await
                .expect("query should succeed")
                .expect("item should be enriched");
            assert!(!meta.needs_review, "item should not be flagged for review");
        }
    }

    /// Verifies that tasks enqueued before [`EnrichmentWorkerPool::reset_counters`]
    /// are discarded by workers after the reset — only tasks enqueued after the
    /// reset (with the bumped generation) are processed.
    #[tokio::test]
    async fn reset_counters_discards_stale_tasks() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let dir = TempDir::new().unwrap();
        let lib = test_support::seed_library(&handle, "gen-reset", LibraryType::Movie, "").await;

        // A provider that blocks until we release a gate, letting us control
        // exactly when workers make progress.
        let gate = Arc::new(tokio::sync::Semaphore::new(0));
        struct GatedProvider {
            gate: Arc<tokio::sync::Semaphore>,
        }
        #[async_trait::async_trait]
        impl MatchProvider for GatedProvider {
            fn name(&self) -> &'static str {
                "gated"
            }
            fn rate_limit(&self) -> Option<RateLimit> {
                None
            }
            async fn search(
                &self,
                _query: &str,
                _media_type: &LibraryType,
            ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
                // Block until we release the gate.
                let _permit = self.gate.acquire().await.unwrap();
                Ok(vec![ProviderSearchResult {
                    provider_id: "gtd-1".into(),
                    title: "Gated Movie".into(),
                    year: Some(2020),
                    media_type: ProviderMediaType::Movie,
                }])
            }
            async fn fetch_details(
                &self,
                _provider_id: &str,
            ) -> Result<ProviderMetadata, ProviderError> {
                Ok(stub_meta("gated"))
            }
        }

        let provider: Arc<dyn MatchProvider> = Arc::new(GatedProvider {
            gate: Arc::clone(&gate),
        });
        let gateway =
            Gateway::new().with_match_providers(LibraryType::Movie, vec![provider.clone()]);
        // Single worker so we can control ordering deterministically.
        let service =
            EnrichmentService::new_for_test(pool.clone(), gateway, EventBus::new(), handle.clone())
                .await
                .with_max_concurrent(1);
        let worker_pool = service.spawn_pool();

        // Seed 4 items: 2 "old" (before reset), 2 "new" (after reset).
        let mut old_ids = Vec::new();
        let mut new_ids = Vec::new();
        for i in 0..2 {
            let filename = format!("Old {i} (2020).mkv");
            let path = dir.path().join(&filename);
            std::fs::write(&path, b"old").unwrap();
            let item = test_support::seed_media_item(&handle, &lib.id, filename.as_str()).await;
            old_ids.push(item.id);
        }
        for i in 0..2 {
            let filename = format!("New {i} (2020).mkv");
            let path = dir.path().join(&filename);
            std::fs::write(&path, b"new").unwrap();
            let item = test_support::seed_media_item(&handle, &lib.id, filename.as_str()).await;
            new_ids.push(item.id);
        }

        // Enqueue old tasks (gen=0).
        let old_tasks: Vec<EnrichmentTask> = old_ids
            .iter()
            .map(|id| EnrichmentTask::Item {
                item_id: id.clone(),
                library_id: lib.id.clone(),
                path: String::new(),
                mtime: 0,
                generation: 0,
            })
            .collect();
        worker_pool
            .enqueue(old_tasks)
            .await
            .expect("enqueue old tasks");

        // The single worker picks up the first old task and blocks in search().
        tokio::time::sleep(Duration::from_millis(100)).await;

        // Reset bumps generation to 1.
        worker_pool.reset_counters(&lib.id);

        // Enqueue new tasks — enqueue stamps them with gen=1.
        let new_tasks: Vec<EnrichmentTask> = new_ids
            .iter()
            .map(|id| EnrichmentTask::Item {
                item_id: id.clone(),
                library_id: lib.id.clone(),
                path: String::new(),
                mtime: 0,
                generation: 0,
            })
            .collect();
        worker_pool
            .enqueue(new_tasks)
            .await
            .expect("enqueue new tasks");

        // Release the gate — the in-flight task completes (gen was valid
        // when it was picked), then the worker discards the second old task
        // (gen=0 != pool gen=1) and processes the two new tasks.
        gate.add_permits(10);

        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let mut new_enriched = 0usize;
            for id in &new_ids {
                if media_metadata::find_optional_by_media_item_id(&pool, id.clone())
                    .await
                    .ok()
                    .flatten()
                    .is_some()
                {
                    new_enriched += 1;
                }
            }
            if new_enriched == 2 {
                break;
            }
            if tokio::time::Instant::now() > deadline {
                let old0 =
                    media_metadata::find_optional_by_media_item_id(&pool, old_ids[0].clone())
                        .await
                        .ok()
                        .flatten()
                        .is_some();
                let old1 =
                    media_metadata::find_optional_by_media_item_id(&pool, old_ids[1].clone())
                        .await
                        .ok()
                        .flatten()
                        .is_some();
                panic!(
                    "new tasks not enriched within 5s: {new_enriched}/2; old0={old0} old1={old1}"
                );
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        // The first old task was in-flight — it may or may not have completed
        // depending on timing. The second old task MUST be discarded (its
        // generation check fails after reset).
        let old1_enriched =
            media_metadata::find_optional_by_media_item_id(&pool, old_ids[1].clone())
                .await
                .ok()
                .flatten()
                .is_some();
        assert!(
            !old1_enriched,
            "second old task should have been discarded by generation bump"
        );
    }

    /// Verifies that `enqueued_total` stays stable throughout processing —
    /// the progress event's `total` field should be the fixed batch size,
    /// not `tp + pen` which fluctuates as items are popped from the channel.
    #[tokio::test]
    async fn enqueued_total_stays_stable_in_progress_events() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let dir = TempDir::new().unwrap();
        let lib = test_support::seed_library(&handle, "total-stable", LibraryType::Movie, "").await;

        // Seed 3 items.
        let mut item_ids = Vec::new();
        for i in 0..3 {
            let filename = format!("Item {i} (2020).mkv");
            let path = dir.path().join(&filename);
            std::fs::write(&path, b"data").unwrap();
            let item = test_support::seed_media_item(&handle, &lib.id, filename.as_str()).await;
            item_ids.push(item.id);
        }

        // Capture progress events.
        let captured: Arc<Mutex<Vec<u64>>> = Arc::new(Mutex::new(Vec::new()));
        struct TotalCapture {
            totals: Arc<Mutex<Vec<u64>>>,
        }
        #[async_trait::async_trait]
        impl EventSubscriber for TotalCapture {
            fn interested_in(&self, _event: &dyn DomainEvent) -> bool {
                true
            }
            async fn handle(&self, event: &dyn DomainEvent) {
                if let Some(e) = event
                    .as_any()
                    .downcast_ref::<crate::events::BulkEnrichmentProgress>()
                {
                    self.totals.lock().unwrap().push(e.total);
                }
            }
        }
        let mut bus = EventBus::new();
        bus.subscribe(TotalCapture {
            totals: Arc::clone(&captured),
        });

        let gateway = Gateway::new().with_match_providers(
            LibraryType::Movie,
            vec![Arc::new(StubProvider::new()) as Arc<dyn MatchProvider>],
        );
        let service = EnrichmentService::new_for_test(pool.clone(), gateway, bus, handle.clone())
            .await
            .with_max_concurrent(3);
        let worker_pool = service.spawn_pool();

        let tasks: Vec<EnrichmentTask> = item_ids
            .iter()
            .map(|id| EnrichmentTask::Item {
                item_id: id.clone(),
                library_id: lib.id.clone(),
                path: String::new(),
                mtime: 0,
                generation: 0,
            })
            .collect();
        let expected_total = tasks.len() as u64;
        worker_pool.enqueue(tasks).await.expect("enqueue tasks");

        // Wait for processing to finish.
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let done = {
                let totals = captured.lock().unwrap();
                !totals.is_empty() && totals.last() == Some(&expected_total)
            };
            if done {
                break;
            }
            if tokio::time::Instant::now() > deadline {
                let totals = captured.lock().unwrap();
                panic!(
                    "events never reached total={expected_total} within 5s; captured totals: {totals:?}"
                );
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        // Every captured total must be the batch size — never tp+pen which
        // would show 1, 2, 3.
        let totals = captured.lock().unwrap();
        for (i, &t) in totals.iter().enumerate() {
            assert_eq!(
                t, expected_total,
                "total at event {i} should be {expected_total}, got {t}"
            );
        }
    }

    /// Show tasks must still run but never inflate item-level progress: a
    /// library with N items + M shows reports N/N, and the show enrichment
    /// completes in the background.
    #[tokio::test]
    async fn show_tasks_do_not_inflate_item_progress() {
        use std::time::Duration;

        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let dir = TempDir::new().unwrap();

        // Movie library with 2 items whose filenames match StubProvider's
        // canned records, so both enrich successfully.
        let movie_lib =
            test_support::seed_library(&handle, "progress-movies", LibraryType::Movie, "").await;
        let mut item_ids = Vec::new();
        for filename in ["Inception (2010).mkv", "The Matrix (1999).mkv"] {
            let path = dir.path().join(filename);
            std::fs::write(&path, b"data").unwrap();
            let item = test_support::seed_media_item(&handle, &movie_lib.id, filename).await;
            item_ids.push(item.id);
        }

        // TV library with a show + season needing enrichment.
        let tv_lib = test_support::seed_library(&handle, "progress-tv", LibraryType::Tv, "").await;
        let t = test_support::now_secs();
        let show = test_support::insert_tv_show(
            &handle,
            &tv_show::NewTvShow {
                library_id: tv_lib.id.clone(),
                title: "Full Test Show".to_owned(),
                provider_id: None,
                provider: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert show");
        test_support::insert_tv_season(
            &handle,
            &tv_season::NewTvSeason {
                show_id: show.id.clone(),
                season_number: 1,
                provider_id: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert season");

        // Capture progress events as (library_id, done, total) triples — the
        // show task now publishes its own tick (D7), and the two libraries in
        // this test have different item totals (2 vs 0).
        let captured: Arc<Mutex<Vec<(String, u64, u64)>>> = Arc::new(Mutex::new(Vec::new()));
        struct ProgressCapture {
            events: Arc<Mutex<Vec<(String, u64, u64)>>>,
        }
        #[async_trait::async_trait]
        impl EventSubscriber for ProgressCapture {
            fn interested_in(&self, _event: &dyn DomainEvent) -> bool {
                true
            }
            async fn handle(&self, event: &dyn DomainEvent) {
                if let Some(e) = event
                    .as_any()
                    .downcast_ref::<crate::events::BulkEnrichmentProgress>()
                {
                    self.events
                        .lock()
                        .unwrap()
                        .push((e.library_id.to_string(), e.done, e.total));
                }
            }
        }
        let mut bus = EventBus::new();
        bus.subscribe(ProgressCapture {
            events: Arc::clone(&captured),
        });

        let gateway = Gateway::new()
            .with_match_providers(LibraryType::Movie, vec![stub_provider()])
            .with_match_providers(LibraryType::Tv, vec![stub_provider(), stub_provider()]);
        let service = EnrichmentService::new_for_test(pool.clone(), gateway, bus, handle.clone())
            .await
            .with_max_concurrent(3);
        let worker_pool = service.spawn_pool();

        // Enqueue the item batch, then the show batch — the same shape the
        // scan orchestrator produces for a TV library.
        let tasks: Vec<EnrichmentTask> = item_ids
            .iter()
            .map(|id| EnrichmentTask::Item {
                item_id: id.clone(),
                library_id: movie_lib.id.clone(),
                path: String::new(),
                mtime: 0,
                generation: 0,
            })
            .collect();
        worker_pool
            .enqueue(tasks)
            .await
            .expect("enqueue item tasks");
        worker_pool
            .enqueue(vec![EnrichmentTask::Show {
                show_id: show.id.clone(),
                library_id: tv_lib.id.clone(),
            }])
            .await
            .expect("enqueue show task");

        // Wait for the items to finish AND the show enrichment to complete.
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let done = {
                let events = captured.lock().unwrap();
                events.iter().map(|(_, done, _)| *done).fold(0, u64::max)
            };
            let show_enriched = tv_show::find_by_id(&pool, show.id.clone())
                .await
                .map(|s| s.poster_url.is_some())
                .unwrap_or(false);
            if done >= 2 && show_enriched {
                break;
            }
            if tokio::time::Instant::now() > deadline {
                panic!(
                    "progress never reached done=2 (got {done}) or show never enriched (poster={show_enriched})"
                );
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        // The movie library's events must report the item-only total — never 3
        // — and done must never exceed the item count. The show task's own
        // tick reports the TV library's item counters, which stay at 0 (D7).
        let events = captured.lock().unwrap();
        assert!(!events.is_empty(), "expected at least one progress event");
        let movie_lid = movie_lib.id.to_string();
        let tv_lid = tv_lib.id.to_string();
        for (lid, done, total) in events.iter() {
            if lid == &movie_lid {
                assert_eq!(
                    *total, 2,
                    "progress total should be the item count (2), got {total}; events: {events:?}"
                );
                assert!(
                    *done <= 2,
                    "done should never exceed the item count, got {done}"
                );
            } else {
                assert_eq!(
                    lid, &tv_lid,
                    "unexpected library in progress events: {lid}; events: {events:?}"
                );
                assert_eq!(
                    *total, 0,
                    "show-only library keeps its item total at 0, got {total}"
                );
                assert_eq!(*done, 0, "show tasks never bump the item done counter");
            }
        }
        assert!(
            events.iter().any(|(lid, _, _)| lid == &tv_lid),
            "show task should publish its own progress tick (D7)"
        );
    }

    /// Verifies that when two libraries share the same pool, progress
    /// events report per-library counts — not pool-wide totals.
    #[tokio::test]
    async fn per_library_counters_are_independent() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let dir_a = TempDir::new().unwrap();
        let dir_b = TempDir::new().unwrap();
        let lib_a = test_support::seed_library(&handle, "lib-a", LibraryType::Movie, "").await;
        let lib_b = test_support::seed_library(&handle, "lib-b", LibraryType::Movie, "").await;

        // Seed 2 items for lib A, 3 items for lib B.
        let mut ids_a = Vec::new();
        let mut ids_b = Vec::new();
        for i in 0..2 {
            let f = format!("A{i}.mkv");
            std::fs::write(dir_a.path().join(&f), b"a").unwrap();
            ids_a.push(
                test_support::seed_media_item(&handle, &lib_a.id, &f)
                    .await
                    .id,
            );
        }
        for i in 0..3 {
            let f = format!("B{i}.mkv");
            std::fs::write(dir_b.path().join(&f), b"b").unwrap();
            ids_b.push(
                test_support::seed_media_item(&handle, &lib_b.id, &f)
                    .await
                    .id,
            );
        }

        // Capture progress events keyed by library_id.
        let captured: Arc<Mutex<Vec<(LibraryId, u64, u64)>>> = Arc::new(Mutex::new(Vec::new()));
        struct Capture {
            events: Arc<Mutex<Vec<(LibraryId, u64, u64)>>>,
        }
        #[async_trait::async_trait]
        impl EventSubscriber for Capture {
            fn interested_in(&self, _event: &dyn DomainEvent) -> bool {
                true
            }
            async fn handle(&self, event: &dyn DomainEvent) {
                if let Some(e) = event
                    .as_any()
                    .downcast_ref::<crate::events::BulkEnrichmentProgress>()
                {
                    self.events
                        .lock()
                        .unwrap()
                        .push((e.library_id.clone(), e.done, e.total));
                }
            }
        }
        let mut bus = EventBus::new();
        bus.subscribe(Capture {
            events: Arc::clone(&captured),
        });

        let gateway = Gateway::new().with_match_providers(
            LibraryType::Movie,
            vec![Arc::new(StubProvider::new()) as Arc<dyn MatchProvider>],
        );
        let service = EnrichmentService::new_for_test(pool.clone(), gateway, bus, handle.clone())
            .await
            .with_max_concurrent(2);
        let worker_pool = service.spawn_pool();

        // Enqueue lib A items.
        worker_pool.reset_counters(&lib_a.id);
        let tasks_a: Vec<EnrichmentTask> = ids_a
            .iter()
            .map(|id| EnrichmentTask::Item {
                item_id: id.clone(),
                library_id: lib_a.id.clone(),
                path: String::new(),
                mtime: 0,
                generation: 0,
            })
            .collect();
        worker_pool
            .enqueue(tasks_a)
            .await
            .expect("enqueue lib A tasks");

        // Enqueue lib B items.
        worker_pool.reset_counters(&lib_b.id);
        let tasks_b: Vec<EnrichmentTask> = ids_b
            .iter()
            .map(|id| EnrichmentTask::Item {
                item_id: id.clone(),
                library_id: lib_b.id.clone(),
                path: String::new(),
                mtime: 0,
                generation: 0,
            })
            .collect();
        worker_pool
            .enqueue(tasks_b)
            .await
            .expect("enqueue lib B tasks");

        // Wait for all 5 items to be processed.
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let (a_done, b_done) = {
                let events = captured.lock().unwrap();
                let a = events
                    .iter()
                    .filter(|(lid, _, _)| *lid == lib_a.id)
                    .map(|(_, done, _)| *done)
                    .fold(0, u64::max);
                let b = events
                    .iter()
                    .filter(|(lid, _, _)| *lid == lib_b.id)
                    .map(|(_, done, _)| *done)
                    .fold(0, u64::max);
                (a, b)
            };
            if a_done >= 2 && b_done >= 3 {
                break;
            }
            if tokio::time::Instant::now() > deadline {
                panic!("timed out: a_done={a_done}, b_done={b_done}");
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        let events = captured.lock().unwrap();
        // Every event for lib A must have total=2.
        for (lid, _, total) in events.iter().filter(|(lid, _, _)| *lid == lib_a.id) {
            assert_eq!(
                *total, 2,
                "lib A event should have total=2, got {total} (library_id={lid})"
            );
        }
        // Every event for lib B must have total=3.
        for (lid, _, total) in events.iter().filter(|(lid, _, _)| *lid == lib_b.id) {
            assert_eq!(
                *total, 3,
                "lib B event should have total=3, got {total} (library_id={lid})"
            );
        }
    }

    // ------------------------------------------------------------------
    // enrich_show — show-level metadata
    // ------------------------------------------------------------------

    #[tokio::test]
    async fn enrich_show_populates_show_metadata() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let lib = test_support::seed_library(&handle, "TV", LibraryType::Tv, "").await;
        let t = test_support::now_secs();

        // Pre-create a show with no metadata.
        let show = test_support::insert_tv_show(
            &db.handle,
            &tv_show::NewTvShow {
                library_id: lib.id.clone(),
                title: "Test Show".to_owned(),
                provider_id: None,
                provider: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert show");

        // Create a season.
        let _season = test_support::insert_tv_season(
            &db.handle,
            &tv_season::NewTvSeason {
                show_id: show.id.clone(),
                season_number: 1,
                provider_id: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert season");

        // The stub provider has a fixed "Test Show" entry with known metadata.
        let service = enrichment_service(pool.clone(), handle.clone()).await;
        service
            .enrich_show(show.id.clone())
            .await
            .expect("enrich_show should succeed");

        // Verify the show was updated.
        let updated = tv_show::find_by_id(&pool, show.id.clone())
            .await
            .expect("find show");
        assert!(
            updated.poster_url.is_some(),
            "poster_url should be populated"
        );
        assert!(updated.overview.is_some(), "overview should be populated");
        assert!(updated.year.is_some(), "year should be populated");
        assert_eq!(
            updated.provider.as_deref(),
            Some("stub"),
            "provider should be set"
        );

        // Verify the season name was populated from provider seasons list.
        let seasons = tv_season::find_by_show_id(&pool, show.id)
            .await
            .expect("find seasons");
        assert!(!seasons.is_empty());
        assert!(
            seasons.iter().any(|s| s.name.is_some()),
            "at least one season should have a name"
        );
    }

    #[tokio::test]
    async fn apply_provider_metadata_for_show_writes_show_metadata() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let lib = test_support::seed_library(&handle, "TV", LibraryType::Tv, "").await;
        let t = test_support::now_secs();

        let show = test_support::insert_tv_show(
            &db.handle,
            &tv_show::NewTvShow {
                library_id: lib.id.clone(),
                title: "Full Test Show".to_owned(),
                provider_id: None,
                provider: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert show");
        let season = test_support::insert_tv_season(
            &db.handle,
            &tv_season::NewTvSeason {
                show_id: show.id.clone(),
                season_number: 1,
                provider_id: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert season");
        let _ = season;

        // A Tv-scoped stub record the apply flow fetches by id.
        let stub = Arc::new(StubProvider::with_custom_data(vec![ProviderMetadata {
            provider_id: "stub-tv-full".into(),
            title: "Full Test Show".into(),
            year: Some(2021),
            media_type: ProviderMediaType::Tv,
            runtime: Some(45),
            overview: Some("A test TV show with full enrichment data.".into()),
            poster_url: Some("https://example.com/posters/tv-full.jpg".into()),
            release_date: Some("2021-05-10".into()),
            vote_average: Some(8.5),
            vote_count: Some(5000),
            content_rating: Some("TV-14".into()),
            provider: "stub".into(),
            genres: vec![],
            cast: vec![],
            crew: vec![],
            seasons: vec![ProviderSeason {
                season_number: 1,
                episode_count: Some(10),
                provider_id: Some("stub-season-1".into()),
                name: Some("Season 1".into()),
                poster_url: None,
                overview: None,
                ..Default::default()
            }],
            artist_credits: vec![],
            ..Default::default()
        }]));
        let gateway = Gateway::new().with_match_providers(LibraryType::Tv, vec![stub]);
        let service =
            EnrichmentService::new(pool.clone(), gateway, EventBus::new(), handle.clone());

        service
            .apply_provider_metadata_for_show(show.id.clone(), "stub", "stub-tv-full")
            .await
            .expect("apply show metadata should succeed");

        let updated = tv_show::find_by_id(&pool, show.id.clone())
            .await
            .expect("find show");
        assert_eq!(updated.title, "Full Test Show");
        assert_eq!(updated.provider.as_deref(), Some("stub"));
        assert_eq!(updated.provider_id.as_deref(), Some("stub-tv-full"));
        assert!(updated.poster_url.is_some());
        assert!(updated.overview.is_some());

        // The reference season gets a name from the applied metadata.
        let seasons = tv_season::find_by_show_id(&pool, show.id)
            .await
            .expect("seasons");
        assert!(seasons.iter().any(|s| s.name.is_some()));
    }

    #[tokio::test]
    async fn manual_apply_via_second_provider_is_additive_and_records_ids() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let lib = test_support::seed_library(&handle, "TV", LibraryType::Tv, "").await;
        let t = test_support::now_secs();

        let show = test_support::insert_tv_show(
            &db.handle,
            &tv_show::NewTvShow {
                library_id: lib.id.clone(),
                title: "HIMYM".to_owned(),
                provider_id: None,
                provider: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert show");
        let season = test_support::insert_tv_season(
            &db.handle,
            &tv_season::NewTvSeason {
                show_id: show.id.clone(),
                season_number: 1,
                provider_id: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert season");
        let _ = season;

        // Use ScriptedProvider (configurable `name()`) so the two providers are
        // genuinely different provider names in the registry.
        let prov_a = Arc::new(ScriptedProvider {
            title: "HIMYM",
            provider: "provA",
            movie_key: "tvdb-tv-101",
            person_key: "p-1",
            person_name: "Actor A",
            person_remotes: vec![mariner_providers::ProviderRemoteId {
                source: "imdb".into(),
                id: "tt0460649".into(),
            }],
        }) as Arc<dyn MatchProvider>;
        let prov_b = Arc::new(ScriptedProvider {
            title: "HIMYM",
            provider: "provB",
            movie_key: "tmdb-tv-201",
            person_key: "p-2",
            person_name: "Actor B",
            person_remotes: vec![mariner_providers::ProviderRemoteId {
                source: "imdb".into(),
                id: "tt0460649".into(),
            }],
        }) as Arc<dyn MatchProvider>;

        // Step 1: enrich the show via provA (the scan path).
        let gateway_a = Gateway::new().with_match_providers(LibraryType::Tv, vec![prov_a.clone()]);
        let service_a = EnrichmentService::new_for_test(
            pool.clone(),
            gateway_a,
            EventBus::new(),
            handle.clone(),
        )
        .await;
        service_a
            .enrich_show_full(show.id.clone())
            .await
            .expect("enrich via provA");

        // Step 2: admin manually re-applies via provB (a DIFFERENT provider).
        let gateway_b = Gateway::new().with_match_providers(LibraryType::Tv, vec![prov_b]);
        let service_b = EnrichmentService::new_for_test(
            pool.clone(),
            gateway_b,
            EventBus::new(),
            handle.clone(),
        )
        .await;
        service_b
            .apply_provider_metadata_for_show(show.id.clone(), "provB", "tmdb-tv-201")
            .await
            .expect("apply via provB");

        // The registry holds BOTH providers' show ids for the SAME show row —
        // the manual apply is additive, it does not clobber or drop the earlier
        // provider's id (Request-C fix). Provider source names are normalized
        // to lowercase at the registry boundary (H1), so "provA"→"prova".
        let ids = mariner_db::models::provider_id::find_ids_for_entity(
            &pool,
            mariner_db::models::provider_id::ProviderIdEntity::Show,
            &show.id.to_string(),
        )
        .await
        .expect("show ids");
        assert!(
            ids.iter()
                .any(|r| r.provider == "prova" && r.provider_key == "tvdb-tv-101"),
            "provA id kept: {ids:?}"
        );
        assert!(
            ids.iter()
                .any(|r| r.provider == "provb" && r.provider_key == "tmdb-tv-201"),
            "provB id recorded: {ids:?}"
        );
    }

    /// Insert an episode media-item linked to a season (helper for the
    /// Phase-3 show-full test). The season's row carries the season number;
    /// the episode only needs a position within it.
    async fn insert_episode_item(
        handle: &WriteActorHandle,
        library_id: &LibraryId,
        season_id: &crate::SeasonId,
        episode_number: i64,
        path: &str,
    ) -> ItemId {
        let t = test_support::now_secs();
        media_item::insert(
            handle,
            &models::NewMediaItem::builder()
                .library_id(library_id.clone())
                .path(path.to_owned())
                .size(1024)
                .mtime(t)
                .season_id(Some(season_id.clone()))
                .episode_number(Some(episode_number))
                .album_id(None)
                .track_number(None)
                .created_at(t)
                .updated_at(t)
                .build()
                .unwrap(),
        )
        .await
        .expect("insert episode item")
        .id
    }

    #[tokio::test]
    async fn enrich_show_full_writes_show_seasons_episodes_and_provider_ids() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let lib = test_support::seed_library(&handle, "TV", LibraryType::Tv, "").await;
        let t = test_support::now_secs();

        // Pre-create the show (no metadata yet) + two seasons.
        let show = test_support::insert_tv_show(
            &db.handle,
            &tv_show::NewTvShow {
                library_id: lib.id.clone(),
                title: "Full Test Show".to_owned(),
                provider_id: None,
                provider: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert show");
        let s1 = test_support::insert_tv_season(
            &db.handle,
            &tv_season::NewTvSeason {
                show_id: show.id.clone(),
                season_number: 1,
                provider_id: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert season 1");
        let _s2 = test_support::insert_tv_season(
            &db.handle,
            &tv_season::NewTvSeason {
                show_id: show.id.clone(),
                season_number: 2,
                provider_id: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert season 2");
        let s2 = _s2;

        // Local episode files: S1E1 & S1E2 (matched by provider), S2E1
        // (matched), S2E3 (NO provider episode — must be skipped, D3).
        let ep_1a = insert_episode_item(&handle, &lib.id, &s1.id, 1, "/episodes/s1e1.mkv").await;
        let ep_1b = insert_episode_item(&handle, &lib.id, &s1.id, 2, "/episodes/s1e2.mkv").await;
        let ep_2a = insert_episode_item(&handle, &lib.id, &s2.id, 1, "/episodes/s2e1.mkv").await;
        let _ep_2x = insert_episode_item(&handle, &lib.id, &s2.id, 3, "/episodes/s2e3.mkv").await;

        // Pre-seed a VERIFIED metadata row for S1E1 — the full path must not
        // clobber it (no-clobber guarantee).
        test_support::insert_media_metadata(
            &handle,
            &media_metadata::NewMediaMetadata::builder()
                .media_item_id(ep_1a.clone())
                .title("My Override Title".to_owned())
                .provider(Some("user".to_owned()))
                .created_at(t)
                .updated_at(t)
                .build()
                .unwrap(),
        )
        .await
        .expect("pre-seed verified metadata");

        // Pre-seed a FLAGGED (needs_review) row for S1E2 — the guarded write
        // may overwrite it, and doing so must clear the flag: definitive
        // show-tree metadata never needs review.
        test_support::insert_media_metadata(
            &handle,
            &media_metadata::NewMediaMetadata::builder()
                .media_item_id(ep_1b.clone())
                .title("Old Flagged Title".to_owned())
                .provider(Some("stub".to_owned()))
                .needs_review(true)
                .created_at(t)
                .updated_at(t)
                .build()
                .unwrap(),
        )
        .await
        .expect("pre-seed needs-review metadata");

        // The stub provider resolves the show and its seasons+episodes.
        let service = enrichment_service(pool.clone(), handle.clone()).await;
        let result = service
            .enrich_show_full(show.id.clone())
            .await
            .expect("enrich_show_full should succeed");

        assert_eq!(result.shows_updated, 1);
        assert_eq!(result.seasons_updated, 2, "both seasons updated");
        assert_eq!(
            result.episodes_written, 2,
            "S1E2 + S2E1 written; S1E1 clobber-guarded; S2E3 unmapped"
        );

        // Show got its canonical provider id + provider recorded.
        let updated = tv_show::find_by_id(&pool, show.id.clone())
            .await
            .expect("find show");
        assert_eq!(updated.provider.as_deref(), Some("stub"));
        assert_eq!(updated.provider_id.as_deref(), Some("stub-tv-full"));
        assert!(updated.poster_url.is_some());

        // Season 1 got a name from the provider.
        let seasons = tv_season::find_by_show_id(&pool, show.id.clone())
            .await
            .expect("find seasons");
        assert!(
            seasons
                .iter()
                .any(|s| s.name.as_deref() == Some("Season 1")),
            "season 1 should get its provider name"
        );

        // S1E1 kept the user's verified row — untouched.
        let s1e1 = media_metadata::find_optional_by_media_item_id(&pool, ep_1a.clone())
            .await
            .expect("query S1E1 metadata")
            .expect("S1E1 metadata should exist");
        assert_eq!(s1e1.title, "My Override Title");
        assert_eq!(s1e1.provider.as_deref(), Some("user"));

        // S1E2 and S2E1 now have provider metadata rows.
        let s1e2 = media_metadata::find_optional_by_media_item_id(&pool, ep_1b.clone())
            .await
            .expect("query S1E2 metadata")
            .expect("S1E2 metadata should be written");
        assert_eq!(s1e2.title, "The Sequel");
        assert!(
            !s1e2.needs_review,
            "overwriting a flagged row must clear needs_review"
        );
        let s2e1 = media_metadata::find_optional_by_media_item_id(&pool, ep_2a.clone())
            .await
            .expect("query S2E1 metadata")
            .expect("S2E1 metadata should be written");
        assert_eq!(s2e1.title, "Arcade");

        // Provider ids recorded for the show and every matched episode.
        let show_ids = mariner_db::models::provider_id::find_ids_for_entity(
            &pool,
            mariner_db::models::provider_id::ProviderIdEntity::Show,
            &show.id.to_string(),
        )
        .await
        .expect("show provider ids");
        assert!(
            show_ids
                .iter()
                .any(|r| r.provider == "stub" && r.provider_key == "stub-tv-full"),
            "show should have a canonical provider-id row"
        );

        for (item, key) in [
            (ep_1a.clone(), "stub-ep-101"),
            (ep_1b.clone(), "stub-ep-102"),
            (ep_2a.clone(), "stub-ep-201"),
        ] {
            let rows = mariner_db::models::provider_id::find_ids_for_entity(
                &pool,
                mariner_db::models::provider_id::ProviderIdEntity::Episode,
                &item.to_string(),
            )
            .await
            .expect("episode provider ids");
            assert!(
                rows.iter()
                    .any(|r| r.provider == "stub" && r.provider_key == key),
                "episode {item} should carry provider-id row {key}"
            );
        }

        // Show-level trailer persisted into tv_show_trailers.
        let trailers: Vec<(String, String)> =
            sqlx::query_as("SELECT name, url FROM tv_show_trailers WHERE show_id = ?1")
                .bind(show.id.clone())
                .fetch_all(&pool)
                .await
                .expect("query show trailers");
        assert_eq!(trailers.len(), 1, "one show trailer persisted");
        assert_eq!(trailers[0].0, "Official Trailer");
        assert_eq!(trailers[0].1, "https://www.youtube.com/watch?v=dQw4w9WgXcQ");

        // Season-1 trailer persisted into tv_season_trailers (seasons are
        // first-class, same trailer capture as shows).
        let season_trailers: Vec<(String, String)> =
            sqlx::query_as("SELECT name, url FROM tv_season_trailers WHERE season_id = ?1")
                .bind(s1.id.clone())
                .fetch_all(&pool)
                .await
                .expect("query season trailers");
        assert_eq!(season_trailers.len(), 1, "one season-1 trailer persisted");
        assert_eq!(season_trailers[0].0, "Season 1 Trailer");
        assert_eq!(
            season_trailers[0].1,
            "https://www.youtube.com/watch?v=season1"
        );

        // Season provider id recorded (seasons are first-class in the registry).
        let season_ids = mariner_db::models::provider_id::find_ids_for_entity(
            &pool,
            mariner_db::models::provider_id::ProviderIdEntity::Season,
            &s1.id.to_string(),
        )
        .await
        .expect("season provider ids");
        assert!(
            season_ids
                .iter()
                .any(|r| r.provider == "stub" && r.provider_key == "stub-season-1"),
            "season 1 should carry its canonical provider-id row"
        );

        // Show-level genres + companies attach to EVERY matched episode (the
        // MAR-019 convention: join tables live at the media_item_id level, so
        // show tags duplicate across episodes and genre/person browse derives
        // show membership from the episode tags).
        let genre_rows: Vec<(String,)> = sqlx::query_as("SELECT id FROM genres WHERE name = ?1")
            .bind("Drama")
            .fetch_all(&pool)
            .await
            .expect("query genre");
        assert_eq!(genre_rows.len(), 1, "genre reconciled exactly once");
        let genre_id = genre_rows[0].0.clone();

        let company_rows: Vec<(String,)> =
            sqlx::query_as("SELECT id FROM companies WHERE name = ?1")
                .bind("Test Studios")
                .fetch_all(&pool)
                .await
                .expect("query company");
        assert_eq!(company_rows.len(), 1, "company reconciled exactly once");
        let company_id = company_rows[0].0.clone();

        for (item, label) in [
            (ep_1a.clone(), "S1E1"),
            (ep_1b.clone(), "S1E2"),
            (ep_2a.clone(), "S2E1"),
        ] {
            let genre_tags: Vec<(String,)> =
                sqlx::query_as("SELECT genre_id FROM media_item_genres WHERE media_item_id = ?1")
                    .bind(item.to_string())
                    .fetch_all(&pool)
                    .await
                    .expect("query episode genre tags");
            assert_eq!(
                genre_tags.len(),
                1,
                "{label}: show genre must attach to the episode"
            );
            assert_eq!(genre_tags[0].0, genre_id);

            let company_tags: Vec<(String,)> = sqlx::query_as(
                "SELECT company_id FROM media_item_companies WHERE media_item_id = ?1",
            )
            .bind(item.to_string())
            .fetch_all(&pool)
            .await
            .expect("query episode company tags");
            assert_eq!(
                company_tags.len(),
                1,
                "{label}: show company must attach to the episode"
            );
            assert_eq!(company_tags[0].0, company_id);
        }

        // The genre + company also carry provider-id rows (identity recorded
        // in the registry, ADI-001).
        let genre_ids = mariner_db::models::provider_id::find_ids_for_entity(
            &pool,
            mariner_db::models::provider_id::ProviderIdEntity::Genre,
            &genre_id,
        )
        .await
        .expect("genre provider ids");
        assert!(
            genre_ids
                .iter()
                .any(|r| r.provider == "stub" && r.provider_key == "18"),
            "genre should carry its provider-id row"
        );

        let company_ids = mariner_db::models::provider_id::find_ids_for_entity(
            &pool,
            mariner_db::models::provider_id::ProviderIdEntity::Company,
            &company_id,
        )
        .await
        .expect("company provider ids");
        assert!(
            company_ids
                .iter()
                .any(|r| r.provider == "stub" && r.provider_key == "999"),
            "company should carry its provider-id row"
        );
    }

    /// Providers routinely omit episode names (TVDb returns null `name` for
    /// many non-English series). The guarded upsert must keep the metadata row
    /// (art/overview/air-date ride on it) with an EMPTY title — the canonical
    /// "unnamed" marker — so the client renders its own localized
    /// "Episode N" fallback from `episode_number`. The read path must tolerate
    /// the empty title (it never 422s browse like the original bug did).
    #[tokio::test]
    async fn unnamed_provider_episodes_store_empty_title_marker() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let lib = test_support::seed_library(&handle, "TV", LibraryType::Tv, "").await;
        let t = test_support::now_secs();

        let show = test_support::insert_tv_show(
            &db.handle,
            &tv_show::NewTvShow {
                library_id: lib.id.clone(),
                title: "Unnamed Episodes Show".to_owned(),
                provider_id: None,
                provider: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert show");
        let season = test_support::insert_tv_season(
            &db.handle,
            &tv_season::NewTvSeason {
                show_id: show.id.clone(),
                season_number: 1,
                provider_id: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert season");

        // Two local files: S1E3 has NO provider name; S1E4 does.
        let ep_3 = insert_episode_item(&handle, &lib.id, &season.id, 3, "/episodes/s1e3.mkv").await;
        let ep_4 = insert_episode_item(&handle, &lib.id, &season.id, 4, "/episodes/s1e4.mkv").await;

        let record = ProviderMetadata {
            provider_id: "stub-tv-unnamed".into(),
            title: "Unnamed Episodes Show".into(),
            year: Some(2020),
            media_type: ProviderMediaType::Tv,
            overview: Some("A show whose episodes have no names.".into()),
            poster_url: Some("https://example.com/posters/unnamed.jpg".into()),
            provider: "stub".into(),
            seasons: vec![mariner_providers::ProviderSeason {
                season_number: 1,
                episode_count: Some(2),
                provider_id: Some("stub-season-1".into()),
                name: Some("Season 1".into()),
                poster_url: None,
                overview: None,
                episodes: vec![
                    mariner_providers::ProviderEpisode {
                        season_number: 1,
                        episode_number: 3,
                        name: None, // the TVDb-shaped gap
                        provider_id: Some("stub-ep-103".into()),
                        still_url: Some("https://example.com/stills/s1e3.jpg".into()),
                        overview: Some("Still has an overview.".into()),
                        ..Default::default()
                    },
                    mariner_providers::ProviderEpisode {
                        season_number: 1,
                        episode_number: 4,
                        name: Some("Named Episode".into()),
                        provider_id: Some("stub-ep-104".into()),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            }],
            ..Default::default()
        };
        let stub: Arc<dyn MatchProvider> = Arc::new(StubProvider::with_custom_data(vec![record]));
        let gateway = Gateway::new().with_match_providers(LibraryType::Tv, vec![stub]);
        let service =
            EnrichmentService::new_for_test(pool.clone(), gateway, EventBus::new(), handle).await;

        let result = service
            .enrich_show_full(show.id.clone())
            .await
            .expect("enrich_show_full should succeed");
        assert_eq!(result.episodes_written, 2);

        // The unnamed episode keeps its row (art/overview ride on it) with the
        // empty "unnamed" marker — never a hardcoded English display string.
        let m3 = media_metadata::find_optional_by_media_item_id(&pool, ep_3.clone())
            .await
            .expect("query S1E3 metadata")
            .expect("S1E3 metadata should be written");
        assert_eq!(m3.title, "");
        assert_eq!(m3.overview.as_deref(), Some("Still has an overview."));

        // The read path tolerates the empty title — effective metadata builds
        // and the episode is browseable (this was the original 422).
        let effective = mariner_db::models::metadata_override::effective_metadata_batch(
            &pool,
            std::slice::from_ref(&ep_3),
        )
        .await
        .expect("effective metadata must build for an unnamed episode");
        assert_eq!(effective.get(&ep_3).map(|m| m.title.as_str()), Some(""));

        let m4 = media_metadata::find_optional_by_media_item_id(&pool, ep_4)
            .await
            .expect("query S1E4 metadata")
            .expect("S1E4 metadata should be written");
        assert_eq!(m4.title, "Named Episode");
    }

    #[tokio::test]
    async fn two_shows_in_one_library_with_same_episode_numbers_never_cross_write() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let lib = test_support::seed_library(&handle, "TV", LibraryType::Tv, "").await;
        let t = test_support::now_secs();

        // Two shows in ONE library, both with an S1E1 file — the C1 scenario:
        // an episode match scoped only by (library_id, season_number,
        // episode_number) would write show A's metadata + provider-id rows onto
        // show B's file (and vice versa), poisoning the identity registry.
        let show_a = test_support::insert_tv_show(
            &handle,
            &tv_show::NewTvShow {
                library_id: lib.id.clone(),
                title: "Alpha".to_owned(),
                provider_id: None,
                provider: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert show A");
        let show_b = test_support::insert_tv_show(
            &handle,
            &tv_show::NewTvShow {
                library_id: lib.id.clone(),
                title: "Beta".to_owned(),
                provider_id: None,
                provider: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert show B");
        let s1_a = test_support::insert_tv_season(
            &handle,
            &tv_season::NewTvSeason {
                show_id: show_a.id.clone(),
                season_number: 1,
                provider_id: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("season A");
        let s1_b = test_support::insert_tv_season(
            &handle,
            &tv_season::NewTvSeason {
                show_id: show_b.id.clone(),
                season_number: 1,
                provider_id: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("season B");
        let ep_a =
            insert_episode_item(&handle, &lib.id, &s1_a.id, 1, "/shows/alpha/s1e1.mkv").await;
        let ep_b = insert_episode_item(&handle, &lib.id, &s1_b.id, 1, "/shows/beta/s1e1.mkv").await;

        // A stub provider with two DISTINCT TV records — each its own show, own
        // S1E1, own provider ids + IMDb ids. The titles match the seeded shows
        // so resolution picks the right record per show.
        let alpha = ProviderMetadata {
            provider_id: "alpha-tv".into(),
            title: "Alpha".into(),
            year: Some(2021),
            media_type: ProviderMediaType::Tv,
            provider: "stub".into(),
            seasons: vec![ProviderSeason {
                season_number: 1,
                provider_id: Some("alpha-season-1".into()),
                name: Some("Season 1".into()),
                episodes: vec![mariner_providers::ProviderEpisode {
                    season_number: 1,
                    episode_number: 1,
                    name: Some("Alpha Pilot".into()),
                    provider_id: Some("alpha-ep-1".into()),
                    remote_ids: vec![mariner_providers::ProviderRemoteId {
                        source: "imdb".into(),
                        id: "tt1111111".into(),
                    }],
                    ..Default::default()
                }],
                ..Default::default()
            }],
            ..Default::default()
        };
        let beta = ProviderMetadata {
            provider_id: "beta-tv".into(),
            title: "Beta".into(),
            year: Some(2022),
            media_type: ProviderMediaType::Tv,
            provider: "stub".into(),
            seasons: vec![ProviderSeason {
                season_number: 1,
                provider_id: Some("beta-season-1".into()),
                name: Some("Season 1".into()),
                episodes: vec![mariner_providers::ProviderEpisode {
                    season_number: 1,
                    episode_number: 1,
                    name: Some("Beta Pilot".into()),
                    provider_id: Some("beta-ep-1".into()),
                    remote_ids: vec![mariner_providers::ProviderRemoteId {
                        source: "imdb".into(),
                        id: "tt2222222".into(),
                    }],
                    ..Default::default()
                }],
                ..Default::default()
            }],
            ..Default::default()
        };
        let stub = StubProvider::with_custom_data(vec![alpha, beta]);
        let gateway = Gateway::new().with_match_providers(LibraryType::Tv, vec![Arc::new(stub)]);
        let service =
            EnrichmentService::new_for_test(pool.clone(), gateway, EventBus::new(), handle.clone())
                .await;

        service
            .enrich_show_full(show_a.id.clone())
            .await
            .expect("enrich Alpha");
        service
            .enrich_show_full(show_b.id.clone())
            .await
            .expect("enrich Beta");

        // Alpha's S1E1 file carries ALPHA's episode metadata, Beta's carries
        // BETA's — no cross-write.
        let md_a = media_metadata::find_optional_by_media_item_id(&pool, ep_a.clone())
            .await
            .expect("query md A")
            .expect("md A written");
        assert_eq!(
            md_a.title, "Alpha Pilot",
            "show A's file must carry show A's episode metadata"
        );
        let md_b = media_metadata::find_optional_by_media_item_id(&pool, ep_b.clone())
            .await
            .expect("query md B")
            .expect("md B written");
        assert_eq!(
            md_b.title, "Beta Pilot",
            "show B's file must carry show B's episode metadata"
        );

        // Registry bindings are scoped to the right rows: each show's episode
        // ids (own key + IMDb remote) land ONLY on its own file's item id.
        use mariner_db::models::provider_id::ProviderIdEntity;
        let ids_a = mariner_db::models::provider_id::find_ids_for_entity(
            &pool,
            ProviderIdEntity::Episode,
            &ep_a.to_string(),
        )
        .await
        .expect("ids A");
        assert!(
            ids_a.iter().any(|r| r.provider_key == "alpha-ep-1"),
            "ep A must carry alpha-ep-1"
        );
        assert!(
            !ids_a.iter().any(|r| r.provider_key == "beta-ep-1"),
            "ep A must NOT carry beta-ep-1 (cross-show write)"
        );
        assert!(ids_a
            .iter()
            .any(|r| r.provider == "imdb" && r.provider_key == "tt1111111"));
        assert!(
            !ids_a.iter().any(|r| r.provider_key == "tt2222222"),
            "ep A must NOT carry Beta's IMDb id"
        );

        let ids_b = mariner_db::models::provider_id::find_ids_for_entity(
            &pool,
            ProviderIdEntity::Episode,
            &ep_b.to_string(),
        )
        .await
        .expect("ids B");
        assert!(
            ids_b.iter().any(|r| r.provider_key == "beta-ep-1"),
            "ep B must carry beta-ep-1"
        );
        assert!(
            !ids_b.iter().any(|r| r.provider_key == "alpha-ep-1"),
            "ep B must NOT carry alpha-ep-1 (cross-show write)"
        );
        assert!(ids_b
            .iter()
            .any(|r| r.provider == "imdb" && r.provider_key == "tt2222222"));
        assert!(
            !ids_b.iter().any(|r| r.provider_key == "tt1111111"),
            "ep B must NOT carry Alpha's IMDb id"
        );
    }
    // ------------------------------------------------------------------

    /// Poll `library.enrichment_status` until it equals `expected` (or panic).
    async fn await_enrichment_status(pool: &SqlitePool, lib: &models::Library, expected: &str) {
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            let stored = library::find_by_id(pool, lib.id.clone())
                .await
                .expect("find library");
            if stored.enrichment_status.as_str() == expected {
                return;
            }
            if tokio::time::Instant::now() > deadline {
                panic!(
                    "enrichment_status never reached {expected:?}, last: {:?}",
                    stored.enrichment_status.as_str()
                );
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    }

    /// A provider whose `search` blocks until a gate is released.
    struct GatedProvider {
        gate: Arc<tokio::sync::Semaphore>,
    }
    #[async_trait::async_trait]
    impl MatchProvider for GatedProvider {
        fn name(&self) -> &'static str {
            "gated"
        }
        async fn search(
            &self,
            _query: &str,
            _media_type: &LibraryType,
        ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
            let _permit = self
                .gate
                .acquire()
                .await
                .map_err(|_| ProviderError::ProviderFailure("gate closed".into()))?;
            Ok(vec![ProviderSearchResult {
                provider_id: "gated-1".into(),
                title: "Gated".into(),
                year: Some(2020),
                media_type: ProviderMediaType::Tv,
            }])
        }
        async fn fetch_details(
            &self,
            _provider_id: &str,
        ) -> Result<ProviderMetadata, ProviderError> {
            Ok(stub_meta("gated"))
        }
    }

    /// A provider that panics in `search` — exercises the show panic arm.
    struct PanicProvider;
    #[async_trait::async_trait]
    impl MatchProvider for PanicProvider {
        fn name(&self) -> &'static str {
            "panic"
        }
        async fn search(
            &self,
            _query: &str,
            _media_type: &LibraryType,
        ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
            panic!("show enrichment search panicked")
        }
        async fn fetch_details(
            &self,
            _provider_id: &str,
        ) -> Result<ProviderMetadata, ProviderError> {
            unreachable!()
        }
    }

    /// Item run completes: the libraries row lands on 'done' with the final
    /// item-only counters.
    #[tokio::test]
    async fn pool_stamps_done_with_final_counters_after_item_run() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let dir = TempDir::new().unwrap();
        let lib =
            test_support::seed_library(&handle, "done-counters", LibraryType::Movie, "").await;

        let mut item_ids = Vec::new();
        for filename in ["Inception (2010).mkv", "The Matrix (1999).mkv"] {
            let path = dir.path().join(filename);
            std::fs::write(&path, b"data").unwrap();
            let item = test_support::seed_media_item(&handle, &lib.id, filename).await;
            item_ids.push(item.id);
        }

        let gateway = Gateway::new().with_match_providers(
            LibraryType::Movie,
            vec![Arc::new(StubProvider::new()) as Arc<dyn MatchProvider>],
        );
        let service =
            EnrichmentService::new_for_test(pool.clone(), gateway, EventBus::new(), handle.clone())
                .await
                .with_max_concurrent(2);
        let worker_pool = service.spawn_pool();

        // The orchestrator's exact sequence: note_run_started → 'running'
        // write (with the enqueue-snapshot item total) → enqueue.
        worker_pool.note_run_started(&lib.id);
        handle
            .update(
                mariner_db::write_actor::WritePriority::Low,
                mariner_db::write_actor::TableName::Libraries,
                vec!["enrichment_status", "enrichment_total"],
                vec![
                    mariner_db::write_actor::SqlValue::text("running"),
                    mariner_db::write_actor::SqlValue::integer(2),
                ],
                vec!["id"],
                vec![mariner_db::write_actor::SqlValue::text(lib.id.as_str())],
            )
            .await
            .expect("stamp running");
        let tasks: Vec<EnrichmentTask> = item_ids
            .iter()
            .map(|id| EnrichmentTask::Item {
                item_id: id.clone(),
                library_id: lib.id.clone(),
                path: String::new(),
                mtime: 0,
                generation: 0,
            })
            .collect();
        worker_pool.enqueue(tasks).await.expect("enqueue");

        await_enrichment_status(&pool, &lib, "done").await;

        let stored = library::find_by_id(&pool, lib.id.clone())
            .await
            .expect("find");
        assert_eq!(stored.enrichment_status, PipelineStatus::Done);
        assert_eq!(stored.enrichment_done, 2);
        assert_eq!(stored.enrichment_total, 2);
        assert_eq!(stored.enrichment_failed, 0);
        assert!(!worker_pool.active(&lib.id), "run finalized → not busy");
    }

    /// Show-only run: `enrichment_total` stays 0, the status must remain
    /// 'running' until the (single) show finishes — `pending_shows` gates
    /// completion without polluting the item counters — then writes done(0,0,0).
    #[tokio::test]
    async fn show_only_run_stays_running_until_show_finishes() {
        use std::time::Duration;

        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let lib = test_support::seed_library(&handle, "show-only", LibraryType::Tv, "").await;
        let t = test_support::now_secs();
        let show = test_support::insert_tv_show(
            &handle,
            &tv_show::NewTvShow {
                library_id: lib.id.clone(),
                title: "Gated Show".to_owned(),
                provider_id: None,
                provider: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert show");
        test_support::insert_tv_season(
            &handle,
            &tv_season::NewTvSeason {
                show_id: show.id.clone(),
                season_number: 1,
                provider_id: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert season");

        let gate = Arc::new(tokio::sync::Semaphore::new(0));
        let gateway = Gateway::new().with_match_providers(
            LibraryType::Tv,
            vec![Arc::new(GatedProvider { gate: gate.clone() }) as Arc<dyn MatchProvider>],
        );

        // Capture the run's terminal tick: `run_complete=true` is the SSE
        // frontend's "the run is really over" signal (a show-first run
        // reports done=0/total=0 on every tick, so the item counters can't
        // mark the end).
        let captured: Arc<Mutex<Vec<(bool, u64)>>> = Arc::new(Mutex::new(Vec::new()));
        struct TerminalCapture {
            events: Arc<Mutex<Vec<(bool, u64)>>>,
        }
        #[async_trait::async_trait]
        impl EventSubscriber for TerminalCapture {
            fn interested_in(&self, _event: &dyn DomainEvent) -> bool {
                true
            }
            async fn handle(&self, event: &dyn DomainEvent) {
                if let Some(e) = event.as_any().downcast_ref::<BulkEnrichmentProgress>() {
                    self.events
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .push((e.run_complete, e.episodes_written));
                }
            }
        }
        let mut bus = EventBus::new();
        bus.subscribe(TerminalCapture {
            events: Arc::clone(&captured),
        });

        let service = EnrichmentService::new_for_test(pool.clone(), gateway, bus, handle.clone())
            .await
            .with_max_concurrent(1);
        let worker_pool = service.spawn_pool();

        worker_pool.note_run_started(&lib.id);
        handle
            .update(
                mariner_db::write_actor::WritePriority::Low,
                mariner_db::write_actor::TableName::Libraries,
                vec!["enrichment_status", "enrichment_total"],
                vec![
                    mariner_db::write_actor::SqlValue::text("running"),
                    mariner_db::write_actor::SqlValue::integer(0),
                ],
                vec!["id"],
                vec![mariner_db::write_actor::SqlValue::text(lib.id.as_str())],
            )
            .await
            .expect("stamp running");
        worker_pool
            .enqueue(vec![EnrichmentTask::Show {
                show_id: show.id.clone(),
                library_id: lib.id.clone(),
            }])
            .await
            .expect("enqueue show");

        // The worker picks the show up and blocks in search — with 0 items,
        // items_done is trivially true, so this proves shows_done is what gates.
        tokio::time::sleep(Duration::from_millis(100)).await;
        let mid = library::find_by_id(&pool, lib.id.clone())
            .await
            .expect("find");
        assert_eq!(
            mid.enrichment_status,
            PipelineStatus::Running,
            "status must stay running while the show is in flight"
        );
        assert_eq!(
            mid.enrichment_total, 0,
            "show-only run keeps item total at 0"
        );
        assert!(worker_pool.active(&lib.id));

        gate.add_permits(1);
        await_enrichment_status(&pool, &lib, "done").await;

        let stored = library::find_by_id(&pool, lib.id.clone())
            .await
            .expect("find");
        assert_eq!(stored.enrichment_status, PipelineStatus::Done);
        assert_eq!(stored.enrichment_done, 0);
        assert_eq!(stored.enrichment_total, 0);
        assert_eq!(stored.enrichment_failed, 0);
        assert_eq!(
            stored.enrichment_episodes_written, 0,
            "the persisted episodes-written counter finalizes with the run"
        );
        assert!(!worker_pool.active(&lib.id));

        // The run published its terminal tick: last event has run_complete
        // true, so the frontend's show-first gate can flip to done.
        let events = captured.lock().unwrap();
        assert!(
            events.iter().any(|(complete, _)| *complete),
            "finalize must publish a run_complete=true tick, captured: {events:?}"
        );
        assert_eq!(
            events.last(),
            Some(&(true, 0)),
            "last tick must be the terminal one (no episodes in the gated run)"
        );
    }

    /// A panicked **final item** task must still finalize the run: the Item
    /// panic arm bumps `failed`/`total_processed` and then calls
    /// `maybe_finalize` — without it the status sticks at 'running'.
    #[tokio::test]
    async fn panicked_final_item_task_still_finalizes_run() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let dir = TempDir::new().unwrap();
        let lib = test_support::seed_library(&handle, "panic-item", LibraryType::Movie, "").await;

        let path = dir.path().join("Panic Item (2020).mkv");
        std::fs::write(&path, b"data").unwrap();
        let item = test_support::seed_media_item(&handle, &lib.id, "Panic Item (2020).mkv").await;

        // The movie provider panics in search — the single item task panics.
        let gateway = Gateway::new().with_match_providers(
            LibraryType::Movie,
            vec![Arc::new(PanicProvider) as Arc<dyn MatchProvider>],
        );
        let service =
            EnrichmentService::new_for_test(pool.clone(), gateway, EventBus::new(), handle.clone())
                .await
                .with_max_concurrent(1);
        let worker_pool = service.spawn_pool();

        worker_pool.note_run_started(&lib.id);
        handle
            .update(
                mariner_db::write_actor::WritePriority::Low,
                mariner_db::write_actor::TableName::Libraries,
                vec!["enrichment_status", "enrichment_total"],
                vec![
                    mariner_db::write_actor::SqlValue::text("running"),
                    mariner_db::write_actor::SqlValue::integer(1),
                ],
                vec!["id"],
                vec![mariner_db::write_actor::SqlValue::text(lib.id.as_str())],
            )
            .await
            .expect("stamp running");
        worker_pool
            .enqueue(vec![EnrichmentTask::Item {
                item_id: item.id,
                library_id: lib.id.clone(),
                path: String::new(),
                mtime: 0,
                generation: 0,
            }])
            .await
            .expect("enqueue item");

        await_enrichment_status(&pool, &lib, "done").await;
        let stored = library::find_by_id(&pool, lib.id.clone())
            .await
            .expect("find");
        assert_eq!(stored.enrichment_status, PipelineStatus::Done);
        assert_eq!(
            stored.enrichment_done, 1,
            "the panicked item counted as processed"
        );
        assert_eq!(
            stored.enrichment_failed, 1,
            "the panicked item counted as failed"
        );
        assert!(!worker_pool.active(&lib.id));
    }

    /// A panicked show task must decrement `pending_shows` (Show panic arm)
    /// and let the run finalize — without it the status sticks at 'running'
    /// and re-scans 409 until a restart.
    #[tokio::test]
    async fn panicked_show_task_still_finalizes_run() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let lib = test_support::seed_library(&handle, "panic-show", LibraryType::Tv, "").await;
        let t = test_support::now_secs();
        let show = test_support::insert_tv_show(
            &handle,
            &tv_show::NewTvShow {
                library_id: lib.id.clone(),
                title: "Panic Show".to_owned(),
                provider_id: None,
                provider: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert show");
        test_support::insert_tv_season(
            &handle,
            &tv_season::NewTvSeason {
                show_id: show.id.clone(),
                season_number: 1,
                provider_id: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert season");

        let gateway = Gateway::new().with_match_providers(
            LibraryType::Tv,
            vec![Arc::new(PanicProvider) as Arc<dyn MatchProvider>],
        );
        let service =
            EnrichmentService::new_for_test(pool.clone(), gateway, EventBus::new(), handle.clone())
                .await
                .with_max_concurrent(1);
        let worker_pool = service.spawn_pool();

        worker_pool.note_run_started(&lib.id);
        handle
            .update(
                mariner_db::write_actor::WritePriority::Low,
                mariner_db::write_actor::TableName::Libraries,
                vec!["enrichment_status", "enrichment_total"],
                vec![
                    mariner_db::write_actor::SqlValue::text("running"),
                    mariner_db::write_actor::SqlValue::integer(0),
                ],
                vec!["id"],
                vec![mariner_db::write_actor::SqlValue::text(lib.id.as_str())],
            )
            .await
            .expect("stamp running");
        worker_pool
            .enqueue(vec![EnrichmentTask::Show {
                show_id: show.id.clone(),
                library_id: lib.id.clone(),
            }])
            .await
            .expect("enqueue show");

        await_enrichment_status(&pool, &lib, "done").await;
        let stored = library::find_by_id(&pool, lib.id.clone())
            .await
            .expect("find");
        assert_eq!(stored.enrichment_status, PipelineStatus::Done);
        assert!(!worker_pool.active(&lib.id));
    }

    /// On-demand `enqueue_show` routes through `pool.enqueue` (accounting
    /// invariant), so `pending_shows` increments and a lone on-demand show
    /// both starts and finalizes a run.
    #[tokio::test]
    async fn on_demand_show_enqueue_routes_through_pool_and_finalizes() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let lib = test_support::seed_library(&handle, "on-demand", LibraryType::Tv, "").await;
        let t = test_support::now_secs();
        let show = test_support::insert_tv_show(
            &handle,
            &tv_show::NewTvShow {
                library_id: lib.id.clone(),
                title: "Test Show".to_owned(),
                provider_id: None,
                provider: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert show");
        test_support::insert_tv_season(
            &handle,
            &tv_season::NewTvSeason {
                show_id: show.id.clone(),
                season_number: 1,
                provider_id: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert season");

        let service = enrichment_service(pool.clone(), handle.clone()).await;
        let worker_pool = service.spawn_pool();

        // Simulate the scan having stamped 'running' (the run the on-demand
        // show now counts against).
        worker_pool.note_run_started(&lib.id);
        handle
            .update(
                mariner_db::write_actor::WritePriority::Low,
                mariner_db::write_actor::TableName::Libraries,
                vec!["enrichment_status", "enrichment_total"],
                vec![
                    mariner_db::write_actor::SqlValue::text("running"),
                    mariner_db::write_actor::SqlValue::integer(0),
                ],
                vec!["id"],
                vec![mariner_db::write_actor::SqlValue::text(lib.id.as_str())],
            )
            .await
            .expect("stamp running");
        service
            .enqueue_show(show.id.clone())
            .await
            .expect("enqueue show");

        await_enrichment_status(&pool, &lib, "done").await;
        let stored = library::find_by_id(&pool, lib.id.clone())
            .await
            .expect("find");
        assert_eq!(stored.enrichment_status, PipelineStatus::Done);
    }

    /// A standalone admin trigger (no scan run in flight) enqueues a single
    /// `Show` task, starts its own tracked run (`running` stamp + busy gate),
    /// and finalizes to `done` once the show — and every present episode via
    /// `EnrichShowFull` — is processed. Verifies the D4 shape: one Show task,
    /// zero per-episode Item tasks (episodes ride the show write; progress
    /// rides `episodes_written`, D7).
    #[tokio::test]
    async fn enqueue_show_starts_and_finalizes_a_standalone_run() {
        use std::time::Duration;

        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let dir = TempDir::new().unwrap();

        // TV library + show that matches StubProvider's "Full Test Show" record.
        let lib = test_support::seed_library(&handle, "enrich-show", LibraryType::Tv, "").await;
        let t = test_support::now_secs();
        let show = test_support::insert_tv_show(
            &handle,
            &tv_show::NewTvShow {
                library_id: lib.id.clone(),
                title: "Full Test Show".to_owned(),
                provider_id: None,
                provider: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert show");
        let season = test_support::insert_tv_season(
            &handle,
            &tv_season::NewTvSeason {
                show_id: show.id.clone(),
                season_number: 1,
                provider_id: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert season");

        // A present, real episode file linked to the season, with no metadata
        // row yet — so `find_enrichable_by_show_id` flags it for enrichment.
        let file_path = dir.path().join("Full Test Show.S01E01.mkv");
        std::fs::write(&file_path, b"episode content").expect("write episode file");
        let meta = std::fs::metadata(&file_path).expect("metadata");
        let episode = media_item::insert(
            &handle,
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
                .season_id(Some(season.id.clone()))
                .episode_number(Some(1))
                .album_id(None)
                .track_number(None)
                .created_at(t)
                .updated_at(t)
                .build()
                .unwrap(),
        )
        .await
        .expect("insert episode");

        let service = enrichment_service(pool.clone(), handle.clone()).await;
        let worker_pool = service.spawn_pool();

        // No run is active yet — this must be a standalone admin trigger.
        assert!(
            !worker_pool.active(&lib.id),
            "no scan run should be in flight before enqueue_show"
        );

        // The predicate sees exactly the present un-enriched episode.
        let enrichable = media_item::find_enrichable_by_show_id(&pool, show.id.clone())
            .await
            .expect("find_enrichable_by_show_id");
        assert_eq!(enrichable.len(), 1, "one present un-enriched episode");
        assert_eq!(enrichable[0].id, episode.id);

        // Standalone trigger: enqueue_show enqueues a single Show task and
        // starts its own tracked run.
        service
            .enqueue_show(show.id.clone())
            .await
            .expect("enqueue show");
        assert!(
            worker_pool.active(&lib.id),
            "enqueue_show should have started a tracked run"
        );

        // The run must show live progress then finalize to `done` — both the
        // show (poster written) and its episode (metadata written) are done.
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        loop {
            if library::find_by_id(&pool, lib.id.clone())
                .await
                .expect("find")
                .enrichment_status
                == PipelineStatus::Done
            {
                break;
            }
            if tokio::time::Instant::now() > deadline {
                panic!("enrichment run did not finalize");
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }

        let stored = library::find_by_id(&pool, lib.id.clone())
            .await
            .expect("find");
        assert_eq!(stored.enrichment_status, PipelineStatus::Done);
        assert!(!worker_pool.active(&lib.id), "run should be finalized");

        // The single Show task enriched the show (poster set) AND its episode
        // (guarded `EnrichShowFull` write — no longer flagged/fallback).
        let enriched_show = tv_show::find_by_id(&pool, show.id)
            .await
            .expect("find show");
        assert!(
            enriched_show.poster_url.is_some(),
            "Show task should have written show metadata"
        );
        let ep_metadata =
            mariner_db::models::media_metadata::find_by_media_item_id(&pool, episode.id)
                .await
                .expect("Show task should have written episode metadata");
        assert!(
            !ep_metadata.needs_review && ep_metadata.provider.as_deref() != Some("fallback"),
            "episode should be successfully enriched (not flagged/fallback)"
        );
    }

    /// Two concurrent standalone admin triggers on the SAME library must not
    /// clobber each other's run accounting: the per-library start lock ensures
    /// exactly one starts the run and the other appends, and the run finalizes
    /// `done` only once BOTH shows' episodes are enriched (not prematurely
    /// after the first).
    /// Two concurrent standalone admin triggers on the SAME library must not
    /// clobber each other's run accounting: the per-library start lock ensures
    /// exactly one starts the run and the other appends, and the run finalizes
    /// `done` only once BOTH shows' episodes are enriched (not prematurely
    /// after the first). Each trigger enqueues a single Show task (D4), and
    /// `pending_shows` gates finalization on both.
    #[tokio::test]
    async fn concurrent_enqueue_show_on_same_library_does_not_clobber_run() {
        use std::time::Duration;

        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let dir = TempDir::new().unwrap();

        let lib =
            test_support::seed_library(&handle, "concurrent-enrich", LibraryType::Tv, "").await;

        // A second stub TV record so BOTH shows resolve (the default stub only
        // knows "Full Test Show" — an unresolvable show would fail its Show
        // task and leave its episode un-enriched, which is not what this test
        // exercises).
        let second_record = ProviderMetadata {
            provider_id: "stub-tv-full-2".into(),
            title: "Second Full Show".into(),
            year: Some(2022),
            media_type: ProviderMediaType::Tv,
            overview: Some("A second full test show.".into()),
            poster_url: Some("https://example.com/posters/tv-full-2.jpg".into()),
            provider: "stub".into(),
            seasons: vec![mariner_providers::types::ProviderSeason {
                season_number: 1,
                name: Some("Season 1".into()),
                episodes: vec![mariner_providers::types::ProviderEpisode {
                    season_number: 1,
                    episode_number: 1,
                    name: Some("Second Pilot".into()),
                    provider_id: Some("stub-ep-201".into()),
                    ..Default::default()
                }],
                ..Default::default()
            }],
            ..Default::default()
        };
        let stub: Arc<dyn MatchProvider> =
            Arc::new(StubProvider::with_custom_data(vec![second_record]));
        let gateway =
            Gateway::new().with_match_providers(LibraryType::Tv, vec![stub_provider(), stub]);
        let service =
            EnrichmentService::new_for_test(pool.clone(), gateway, EventBus::new(), handle.clone())
                .await;
        let worker_pool = service.spawn_pool();

        async fn seed_show_with_episode(
            handle: &WriteActorHandle,
            dir: &TempDir,
            lib: &models::Library,
            title: &str,
        ) -> (ShowId, ItemId) {
            let t = test_support::now_secs();
            let show = test_support::insert_tv_show(
                handle,
                &tv_show::NewTvShow {
                    library_id: lib.id.clone(),
                    title: title.to_owned(),
                    provider_id: None,
                    provider: None,
                    created_at: t,
                    updated_at: t,
                },
            )
            .await
            .expect("insert show");
            let season = test_support::insert_tv_season(
                handle,
                &tv_season::NewTvSeason {
                    show_id: show.id.clone(),
                    season_number: 1,
                    provider_id: None,
                    created_at: t,
                    updated_at: t,
                },
            )
            .await
            .expect("insert season");

            // Distinct paths per show (stub shows share the title prefix but
            // the paths must be unique across the library).
            let slug = title.to_lowercase().replace(' ', "_");
            let file_path = dir.path().join(format!("{slug}.S01E01.mkv"));
            std::fs::write(&file_path, b"episode content").expect("write episode file");
            let meta = std::fs::metadata(&file_path).expect("metadata");
            let episode = media_item::insert(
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
                    .season_id(Some(season.id.clone()))
                    .episode_number(Some(1))
                    .album_id(None)
                    .track_number(None)
                    .created_at(t)
                    .updated_at(t)
                    .build()
                    .unwrap(),
            )
            .await
            .expect("insert episode");
            (show.id, episode.id)
        }

        // Two distinct shows that both match the stub provider, so each has
        // exactly one present un-enriched episode.
        let (show_a, ep_a) = seed_show_with_episode(&handle, &dir, &lib, "Full Test Show").await;
        let (show_b, ep_b) = seed_show_with_episode(&handle, &dir, &lib, "Second Full Show").await;

        // Fire both standalone triggers concurrently.
        let (a, b) = tokio::join!(service.enqueue_show(show_a), service.enqueue_show(show_b),);
        a.expect("enqueue show A");
        b.expect("enqueue show B");

        // Wait for the run to finalize.
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        loop {
            if library::find_by_id(&pool, lib.id.clone())
                .await
                .expect("find")
                .enrichment_status
                == PipelineStatus::Done
            {
                break;
            }
            if tokio::time::Instant::now() > deadline {
                panic!("enrichment run did not finalize");
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }

        let stored = library::find_by_id(&pool, lib.id.clone())
            .await
            .expect("find");
        assert_eq!(stored.enrichment_status, PipelineStatus::Done);
        assert!(!worker_pool.active(&lib.id), "run should be finalized");

        // Both episodes must be enriched — if the run had finalized early (the
        // race this lock prevents), one of these would still lack metadata.
        for ep_id in [ep_a, ep_b] {
            mariner_db::models::media_metadata::find_by_media_item_id(&pool, ep_id)
                .await
                .expect("episode should have been enriched before the run finalized");
        }
    }
}
