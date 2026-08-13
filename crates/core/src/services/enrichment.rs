//! Metadata enrichment service — turns freshly-scanned media items into
//! fully-populated ones by querying providers for metadata (genres, cast,
//! crew, seasons, artist/album linkage).
//!
//! Technical probing is handled by the standalone [`super::probe::ProbeService`]
//! and its [`ProbeWorkerPool`] — independent of enrichment.
//!
//! This is wired as a distinct operation — not auto-chained to scanning.

use crate::domain::{ItemId, LibraryId, ShowId};
use crate::events::{BulkEnrichmentProgress, EventBus, ItemMetadataUpdated};
use crate::filename_parser::{self, ParsedFilename};
use crate::metadata::gateway::Gateway;
use crate::metadata::{GatewayError, NfoError, ProviderError, ProviderMetadata};
use crate::models::media_item::{self, MediaItem};
use crate::models::media_metadata;
#[cfg(test)]
use crate::models::media_metadata::UpsertMetadata;
#[cfg(test)]
use crate::models::{genre, person};
use crate::models::{tv_season, tv_show, LibraryType, ModelError};
// Tests reference items via `models::Foo`.
#[cfg(test)]
use crate::models;
use crate::parental::ContentRestriction;
use crate::services::parental::assert_item_viewable;
use crate::write_actor::{WriteActorHandle, WriteCommand};
use futures_util::FutureExt;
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
    tx: mpsc::UnboundedSender<EnrichmentTask>,
    #[allow(dead_code)]
    counters: Arc<Mutex<HashMap<LibraryId, Arc<EnrichmentCounters>>>>,
}

impl EnrichmentWorkerPool {
    /// Enqueue a batch of enrichment tasks. Non-blocking — returns immediately.
    /// Stamps each [`EnrichmentTask::Item`] with the pool's current scan
    /// generation so workers discard stale item tasks when a new scan starts
    /// mid-processing. Show tasks are never generation-gated.
    ///
    /// Only [`EnrichmentTask::Item`] tasks feed the progress counters — show
    /// tasks still run, but must not inflate the item-level
    /// [`BulkEnrichmentProgress`] users see in the UI.
    pub fn enqueue(&self, tasks: Vec<EnrichmentTask>) {
        if tasks.is_empty() {
            return;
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
        c.enqueued_total.fetch_add(item_count, Ordering::Relaxed);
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
            if self.tx.send(task).is_err() {
                tracing::warn!(
                    "enrichment pool channel closed — {} of {} tasks could not be enqueued",
                    i,
                    count
                );
                break;
            }
        }
    }

    /// Reset per-library counters and bump the scan generation. Called by
    /// the orchestrator before enqueuing items for a new scan.
    pub fn reset_counters(&self, library_id: &LibraryId) {
        enrichment_counters_for(&self.counters, library_id).reset();
    }
}

// ---------------------------------------------------------------------------
// Enrichment service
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
    /// Sender into the enrichment pool — populated by [`spawn_pool`].
    /// API handlers use this to enqueue on-demand show enrichment
    /// through the same worker pool as batch scans.
    pool_tx: Arc<Mutex<Option<mpsc::UnboundedSender<EnrichmentTask>>>>,
    /// WriteActor handle — all enrichment writes go through the actor.
    write_actor: WriteActorHandle,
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
            pool_tx: Arc::new(Mutex::new(None)),
            write_actor,
        }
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
    /// The pool lives until dropped. Workers pull from an unbounded channel,
    /// acquire semaphore permits to bound concurrency, and process each item's
    /// metadata (provider search + fetch + DB write). Publishes
    /// [`BulkEnrichmentProgress`] events for SSE every 10 items.
    ///
    /// Spawn background workers that process tasks from the pool's internal
    /// channel. Returns a handle the orchestrator uses to enqueue batches.
    ///
    /// Stores a clone of the sender on `self` so API handlers can enqueue
    /// on-demand show enrichment through the same pool.
    pub fn spawn_pool(&self) -> EnrichmentWorkerPool {
        {
            let tx_guard = self.pool_tx.lock().unwrap_or_else(|e| e.into_inner());
            assert!(
                tx_guard.is_none(),
                "spawn_pool called twice on the same EnrichmentService — \
                 each service clone produces exactly one pool; \
                 clone the service first if you need a second pool"
            );
        }

        let (tx, rx) = mpsc::unbounded_channel::<EnrichmentTask>();
        let rx = Arc::new(tokio::sync::Mutex::new(rx));

        // Store a clone so `enqueue_show` (and the admin endpoint) can send
        // show tasks through the same channel.
        *self.pool_tx.lock().unwrap_or_else(|e| e.into_inner()) = Some(tx.clone());

        let counters: Arc<Mutex<HashMap<LibraryId, Arc<EnrichmentCounters>>>> =
            Arc::new(Mutex::new(HashMap::new()));

        let events = self.events.clone();
        let sem = Arc::new(tokio::sync::Semaphore::new(self.max_concurrent));
        let max_concurrent = self.max_concurrent;

        if max_concurrent == 0 {
            tracing::warn!(
                "enrichment pool spawned with max_concurrent=0 — no workers will process tasks"
            );
        }

        for _ in 0..max_concurrent {
            let svc = self.clone();
            let rx = Arc::clone(&rx);
            let counters = Arc::clone(&counters);
            let events = events.clone();
            let sem = Arc::clone(&sem);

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

                    let outcome = std::panic::AssertUnwindSafe(async {
                        match &task {
                            EnrichmentTask::Item { item_id, path, .. } => {
                                let enrich_result = tokio::time::timeout(
                                    svc.per_item_timeout,
                                    svc.enrich_item(item_id.clone(), None),
                                )
                                .await;

                                let c = enrichment_counters_for(&counters, &lid2);

                                match enrich_result {
                                    Ok(Ok(())) => {
                                        c.enriched.fetch_add(1, Ordering::Relaxed);
                                    }
                                    Ok(Err(_)) | Err(_) => {
                                        c.failed.fetch_add(1, Ordering::Relaxed);
                                        c.failed_paths
                                            .lock()
                                            .unwrap_or_else(|e| e.into_inner())
                                            .push(path.clone());
                                    }
                                }
                            }
                            EnrichmentTask::Show { show_id, .. } => {
                                if let Err(e) = svc.enrich_show(show_id.clone()).await {
                                    tracing::warn!(
                                        show_id = %show_id,
                                        error = %e,
                                        "show enrichment failed"
                                    );
                                }
                            }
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
                                let paths = c
                                    .failed_paths
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner())
                                    .clone();
                                events
                                    .publish(&BulkEnrichmentProgress {
                                        library_id: lid2.clone(),
                                        done: tp,
                                        total,
                                        enriched: c.enriched.load(Ordering::Relaxed),
                                        skipped: 0,
                                        failed: c.failed.load(Ordering::Relaxed),
                                        failed_paths: paths,
                                    })
                                    .await;
                            }
                        }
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
                            }
                            EnrichmentTask::Show { show_id, .. } => {
                                tracing::error!(
                                    show_id = %show_id,
                                    panic = %msg,
                                    "enrichment pool worker: show task panicked — continuing"
                                );
                            }
                        }
                    }
                }
            });
        }

        EnrichmentWorkerPool { tx, counters }
    }

    /// Enqueue a show for enrichment through the worker pool.
    ///
    /// Looks up the show's library for the task payload, then sends a
    /// [`EnrichmentTask::Show`] through the pool channel. Returns immediately —
    /// the actual enrichment runs asynchronously in a background worker. Used
    /// by the `POST /shows/{id}/enrich` admin endpoint.
    ///
    /// Show tasks are deliberately excluded from the progress counters — they
    /// are show-level background work, not item enrichment, so they never
    /// inflate the [`BulkEnrichmentProgress`] the UI reports.
    pub async fn enqueue_show(&self, show_id: ShowId) -> Result<(), EnrichmentError> {
        let tx = self
            .pool_tx
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .ok_or_else(|| {
                EnrichmentError::Provider(ProviderError::ProviderFailure(
                    "enrichment pool not spawned — call spawn_pool first".into(),
                ))
            })?;

        let show = tv_show::find_by_id(&self.pool, show_id).await?;
        let library_id = show.library_id;

        let task = EnrichmentTask::Show {
            show_id: show.id,
            library_id,
        };

        tx.send(task).map_err(|_| {
            EnrichmentError::Provider(ProviderError::ProviderFailure(
                "enrichment pool channel closed".into(),
            ))
        })?;

        Ok(())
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
        let parsed = filename_parser::parse_filename(Path::new(&item.path), &library_type)
            .ok_or_else(|| EnrichmentError::UnparseableFilename(item.path.clone()))?;

        // 3. Get metadata — NFO-first, fall back to network providers.
        //    Gated through the rate-limiting queue: concurrent enrich_item
        //    callers serialise on network I/O, protecting provider APIs.
        let (provider_metadata, needs_review) = {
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
                .await?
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
                needs_review,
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
                item_id,
                provider: provider_metadata.provider.clone(),
            })
            .await;

        Ok(())
    }

    /// Enrich a show with metadata from the provider.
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
        // season has a name, there's nothing to do.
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

        let (metadata, _needs_review) = self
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

        for (i, item) in items.iter().enumerate() {
            // Check for cancellation before dispatching.
            if cancel.load(Ordering::Relaxed) {
                // Items before the break were already enriched; items after
                // the break are skipped entirely.
                break;
            }

            // Per-item pre-check: skip items that were enriched between the
            // pre-filter and now (rare race, but cheap to catch).
            if let Ok(Some(existing)) =
                media_metadata::find_optional_by_media_item_id(&self.pool, item.id.clone()).await
            {
                if !existing.needs_review {
                    report.items_skipped += 1;
                    continue;
                }
            }

            // enrich_item acquires its own semaphore permit for network I/O.
            let item_id = item.id.clone();
            let item_path = item.path.clone();

            // Per-item timeout: configurable via [enrichment] per_item_timeout_seconds.
            let result =
                tokio::time::timeout(self.per_item_timeout, self.enrich_item(item_id, None)).await;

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
                        failed_paths: Vec::new(),
                    })
                    .await;
            }
        }

        Ok(report)
    }

    // ---- internal helpers ---------------------------------------------------

    /// Resolve metadata for a media item: try NFO first, fall back to network
    /// providers. Returns the metadata and whether the match was ambiguous.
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
    ) -> Result<(ProviderMetadata, bool), EnrichmentError> {
        // NFO-first check: if a co-located .nfo file exists, use it.
        let nfo_path = crate::metadata::nfo_path_for(Path::new(path));
        if nfo_path.exists() {
            let nfo_path_clone = nfo_path.clone();
            let nfo_result =
                tokio::task::spawn_blocking(move || crate::metadata::import(&nfo_path_clone))
                    .await
                    .map_err(|e| {
                        EnrichmentError::Nfo(NfoError::IoError(format!(
                            "spawn_blocking failed: {e}"
                        )))
                    })?;

            match nfo_result {
                Ok(provider_metadata) => {
                    return Ok((provider_metadata, false));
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
    ) -> Result<(ProviderMetadata, bool), EnrichmentError> {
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

/// Normalize a name to lowercase for case-insensitive matching.
pub(crate) fn normalize_name(s: &str) -> String {
    s.trim().to_lowercase()
}

// ---- tests ----

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::{DomainEvent, EventSubscriber};
    use crate::metadata::gateway::Gateway;
    use crate::metadata::{
        MatchProvider, ProviderCastMember, ProviderCrewMember, ProviderMediaType, ProviderMetadata,
        ProviderSearchResult, RateLimit, StubProvider,
    };
    use crate::models::media_item;
    use crate::test_support;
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
            setup_library_with_item(&handle, LibraryType::Movie, &dir, "Example Title (2010).mkv")
                .await;

        // Write a co-located NFO file.
        let nfo_path = crate::metadata::nfo_path_for(&dir.path().join("Example Title (2010).mkv"));
        let nfo_xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<movie>
    <title>Example Title</title>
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
        assert_eq!(meta.title, "Example Title");
        assert_eq!(meta.year, Some(2010));
    }

    // ---- Provider precedence tests ----

    #[tokio::test]
    async fn ambiguous_match_is_auto_resolved_and_flagged_needs_review() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let dir = TempDir::new().expect("temp dir");

        // Use "Example Title" which matches 2 stub results (movie + TV).
        // No year in filename so the match remains ambiguous.
        let (_lib, item) =
            setup_library_with_item(&handle, LibraryType::Movie, &dir, "Example Title.mkv").await;

        let service = enrichment_service(pool.clone(), handle.clone()).await;
        service
            .enrich_item(item.id.clone(), None)
            .await
            .expect("enrichment should succeed");

        let meta = media_metadata::find_by_media_item_id(&pool, item.id)
            .await
            .expect("metadata should exist");
        assert!(
            meta.needs_review,
            "ambiguous match should be flagged needs_review"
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
        assert!(genre_names.contains(&"action"));
        assert!(genre_names.contains(&"adventure"));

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
                    }],
                    crew: vec![ProviderCrewMember {
                        provider_id: Some("director-1".into()),
                        name: "Director One".into(),
                        job: "Director".into(),
                        image_url: Some("https://img.example/director.jpg".into()),
                    }],
                    seasons: vec![],
                    artist_credits: vec![],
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

        let crew = person::find_crew_for_item(&pool, item.id)
            .await
            .expect("find crew");
        assert_eq!(crew.len(), 1, "one crew member persisted");
        assert_eq!(
            crew[0].headshot_url.as_deref(),
            Some("https://img.example/director.jpg"),
            "crew headshot_url must round-trip"
        );
    }

    #[tokio::test]
    async fn already_enriched_item_is_skipped() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let dir = TempDir::new().expect("temp dir");

        let (_lib, item) =
            setup_library_with_item(&handle, LibraryType::Movie, &dir, "Example Title (2010).mkv")
                .await;

        // Pre-populate metadata with needs_review=false.
        test_support::upsert_media_metadata(
            &db.handle,
            &db.pool,
            UpsertMetadata {
                media_item_id: item.id,
                metadata: &StubProvider::new()
                    .fetch_details("stub-movie-example_title")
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
            setup_library_with_item(&handle, LibraryType::Movie, &dir, "Example Title (2010).mkv")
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
            setup_library_with_item(&handle, LibraryType::Movie, &dir, "Example Title (2010).mkv")
                .await;

        // Pre-populate with needs_review=true.
        test_support::upsert_media_metadata(
            &db.handle,
            &db.pool,
            UpsertMetadata {
                media_item_id: item.id.clone(),
                metadata: &StubProvider::new()
                    .fetch_details("stub-movie-example_title")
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
            setup_library_with_item(&handle, LibraryType::Movie, &dir, "Example Title (2010).mkv")
                .await;

        // Give the item an R rating.
        test_support::insert_media_metadata(
            &db.handle,
            &models::NewMediaMetadata::builder()
                .media_item_id(item.id.clone())
                .title("Example Title".to_owned())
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
        worker_pool.enqueue(tasks);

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
        worker_pool.enqueue(old_tasks);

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
        worker_pool.enqueue(new_tasks);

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
        worker_pool.enqueue(tasks);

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
        for filename in ["Example Title (2010).mkv", "Example Title (1999).mkv"] {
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

        // Capture progress events as (done, total) pairs.
        let captured: Arc<Mutex<Vec<(u64, u64)>>> = Arc::new(Mutex::new(Vec::new()));
        struct ProgressCapture {
            events: Arc<Mutex<Vec<(u64, u64)>>>,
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
                    self.events.lock().unwrap().push((e.done, e.total));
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
        worker_pool.enqueue(tasks);
        worker_pool.enqueue(vec![EnrichmentTask::Show {
            show_id: show.id.clone(),
            library_id: tv_lib.id.clone(),
        }]);

        // Wait for the items to finish AND the show enrichment to complete.
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let done = {
                let events = captured.lock().unwrap();
                events.iter().map(|(done, _)| *done).fold(0, u64::max)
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

        // Every event must report the item-only total — never 3 — and done
        // must never exceed the item count.
        let events = captured.lock().unwrap();
        assert!(!events.is_empty(), "expected at least one progress event");
        for (done, total) in events.iter() {
            assert_eq!(
                *total, 2,
                "progress total should be the item count (2), got {total}; events: {events:?}"
            );
            assert!(
                *done <= 2,
                "done should never exceed the item count, got {done}"
            );
        }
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
        worker_pool.enqueue(tasks_a);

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
        worker_pool.enqueue(tasks_b);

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
}
