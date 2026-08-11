//! Metadata enrichment service — turns freshly-scanned media items into
//! fully-populated ones by querying providers for metadata (genres, cast,
//! crew, seasons, artist/album linkage).
//!
//! Technical probing is handled by the standalone [`super::probe::ProbeService`]
//! and its [`ProbeWorkerPool`] — independent of enrichment.
//!
//! This is the central use case of MAR-024, wired as a distinct operation
//! (not auto-chained to scanning per the task's design decision).

use crate::domain::{GenreId, ItemId, LibraryId, PersonId, ShowId};
use crate::events::{BulkEnrichmentProgress, EventBus, ItemMetadataUpdated};
use crate::filename_parser::{self, ParsedFilename};
use crate::metadata::gateway::Gateway;
use crate::metadata::{GatewayError, NfoError, ProviderError, ProviderMetadata};
use crate::models::genre::{self, NewGenre, NewMediaItemGenre};
use crate::models::media_item::{self, LinkToAlbumParams, LinkToSeasonParams, MediaItem};
use crate::models::media_metadata::{self, UpsertMetadata};
use crate::models::person::{self, NewMediaItemCast, NewMediaItemCrew, NewPerson};
#[allow(unused_imports)]
use crate::models::{self, album, artist, tv_season, tv_show, LibraryType, ModelError};
use crate::parental::ContentRestriction;
use crate::services::parental::assert_item_viewable;
use crate::write_actor::{WriteActorHandle, WriteCommand};
use futures_util::FutureExt;
use sqlx::SqlitePool;
use std::collections::{HashMap, HashSet};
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
        c.enqueued_total.fetch_add(count, Ordering::Relaxed);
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
                                let c = enrichment_counters_for(&counters, &lid2);
                                match svc.enrich_show(show_id.clone()).await {
                                    Ok(()) => {
                                        c.enriched.fetch_add(1, Ordering::Relaxed);
                                    }
                                    Err(e) => {
                                        c.failed.fetch_add(1, Ordering::Relaxed);
                                        tracing::warn!(
                                            show_id = %show_id,
                                            error = %e,
                                            "show enrichment failed"
                                        );
                                    }
                                }
                            }
                        }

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
                    })
                    .catch_unwind()
                    .await;

                    if let Err(panic) = outcome {
                        let c = enrichment_counters_for(&counters, &lid);
                        c.failed.fetch_add(1, Ordering::Relaxed);
                        c.total_processed.fetch_add(1, Ordering::Relaxed);
                        let msg = panic
                            .downcast_ref::<&str>()
                            .map(|s| s.to_string())
                            .or_else(|| panic.downcast_ref::<String>().cloned())
                            .unwrap_or_else(|| "unknown panic".to_owned());
                        match &task {
                            EnrichmentTask::Item { item_id, path, .. } => {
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
    /// Looks up the show's library to stamp the correct enqueued-total
    /// counter, then sends a [`EnrichmentTask::Show`] through the pool
    /// channel. Returns immediately — the actual enrichment runs
    /// asynchronously in a background worker. Used by the
    /// `POST /shows/{id}/enrich` admin endpoint.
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
    /// (MAR-034) rejects restricted items (404) so a restricted user cannot
    /// access the content via the enrichment trigger.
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
                library_id: show.library_id,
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

    /// Write metadata inside a transaction.
    #[allow(dead_code)]
    async fn write_metadata_in_tx(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        item_id: ItemId,
        metadata: &ProviderMetadata,
        needs_review: bool,
    ) -> Result<(), EnrichmentError> {
        media_metadata::upsert_from_provider(
            &mut **tx,
            UpsertMetadata {
                media_item_id: item_id,
                metadata,
                needs_review,
            },
        )
        .await?;
        Ok(())
    }

    /// Write linked tables inside a transaction.
    #[allow(dead_code)]
    async fn write_linked_tables_in_tx(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        item_id: ItemId,
        library_id: LibraryId,
        metadata: &ProviderMetadata,
        parsed: &ParsedFilename,
        library_type: &LibraryType,
    ) -> Result<(), EnrichmentError> {
        match library_type {
            LibraryType::Tv => {
                self.write_tv_linkage_in_tx(tx, item_id.clone(), library_id, metadata, parsed)
                    .await?;
            }
            LibraryType::Music => {
                self.write_music_linkage_in_tx(tx, item_id.clone(), metadata, parsed)
                    .await?;
            }
            _ => {}
        }

        self.write_genres_in_tx(tx, item_id.clone(), &metadata.genres)
            .await?;
        self.write_cast_in_tx(tx, item_id.clone(), &metadata.cast)
            .await?;
        self.write_crew_in_tx(tx, item_id, &metadata.crew).await?;

        Ok(())
    }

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

    // ---- write helpers (all inside transaction) ----

    #[allow(dead_code)]
    async fn write_tv_linkage_in_tx(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        item_id: ItemId,
        library_id: LibraryId,
        // Passed for signature compatibility; show metadata is now handled
        // by `enrich_show` (Phase 5) — episode provider IDs no longer leak
        // into the show record.
        _metadata: &ProviderMetadata,
        parsed: &ParsedFilename,
    ) -> Result<(), EnrichmentError> {
        let show_name = crate::services::enrichment::normalize_name(&parsed.title);

        // Scanner already created the show scaffold — just look it up.
        // Fallback: create if somehow missing (shouldn't happen).
        let show =
            match tv_show::find_by_title_and_library(&mut **tx, &show_name, library_id.clone())
                .await?
            {
                Some(s) => s,
                None => {
                    let now = crate::util::now_secs()?;
                    tv_show::insert(
                        &mut **tx,
                        &tv_show::NewTvShow {
                            library_id,
                            title: parsed.title.clone(),
                            provider_id: None,
                            provider: None,
                            created_at: now,
                            updated_at: now,
                        },
                    )
                    .await?
                }
            };

        // Link episode to season. The scanner already created the season scaffold
        // and set season_id on new items. For items scanned before Phase 1, this
        // is the first time they get linked — scanner-created items already have
        // the link and this is a no-op update.
        if let Some(season_number) = parsed.season {
            // Try to find the scanner-created season first.
            let season = match tv_season::find_by_show_id_and_season_number(
                &mut **tx,
                show.id.clone(),
                season_number,
            )
            .await?
            {
                Some(s) => s,
                None => {
                    // Scanner didn't create this season (shouldn't happen, but
                    // handle gracefully — e.g. multi-episode file, or the
                    // filename parser extracted a season the scanner missed).
                    let now = crate::util::now_secs()?;
                    tv_season::insert(
                        &mut **tx,
                        &tv_season::NewTvSeason {
                            show_id: show.id.clone(),
                            season_number,
                            provider_id: None,
                            created_at: now,
                            updated_at: now,
                        },
                    )
                    .await?
                }
            };

            for &episode_number in &parsed.episodes {
                media_item::link_to_season(
                    tx,
                    &LinkToSeasonParams {
                        id: item_id.clone(),
                        season_id: season.id.clone(),
                        episode_number,
                    },
                )
                .await?;
            }
        }

        Ok(())
    }

    #[allow(dead_code)]
    async fn write_music_linkage_in_tx(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        item_id: ItemId,
        metadata: &ProviderMetadata,
        parsed: &ParsedFilename,
    ) -> Result<(), EnrichmentError> {
        let artist_name = metadata
            .artist_credits
            .first()
            .map(|a| normalize_name(&a.name))
            .or_else(|| parsed.artist_hint.as_ref().map(|n| normalize_name(n)));

        if let Some(artist_name) = artist_name {
            let artist =
                match artist::find_by_name_case_insensitive(&mut **tx, &artist_name).await? {
                    Some(a) => a,
                    None => {
                        let now = crate::util::now_secs()?;
                        artist::insert(
                            &mut **tx,
                            &artist::NewArtist::builder()
                                .name(artist_name)
                                .provider_id(
                                    metadata
                                        .artist_credits
                                        .first()
                                        .and_then(|a| a.provider_id.clone()),
                                )
                                .provider(Some(metadata.provider.clone()))
                                .created_at(now)
                                .updated_at(now)
                                .build()
                                .map_err(EnrichmentError::Repository)?,
                        )
                        .await?
                    }
                };

            let album_title = match &parsed.album_hint {
                Some(hint) => normalize_name(hint),
                None => return Ok(()),
            };

            let album = match album::find_by_artist_id_and_title(
                &mut **tx,
                artist.id.clone(),
                &album_title,
            )
            .await?
            {
                Some(a) => a,
                None => {
                    let now = crate::util::now_secs()?;
                    album::insert(
                        tx,
                        &album::NewAlbum::builder()
                            .artist_id(artist.id)
                            .title(album_title)
                            .year(metadata.year)
                            .provider_id(None)
                            .created_at(now)
                            .updated_at(now)
                            .build()
                            .map_err(EnrichmentError::Repository)?,
                    )
                    .await?
                }
            };

            if let Some(track_number) = parsed.track_number {
                media_item::link_to_album(
                    tx,
                    &LinkToAlbumParams {
                        id: item_id,
                        album_id: album.id,
                        track_number,
                    },
                )
                .await?;
            }
        }

        Ok(())
    }

    #[allow(dead_code)]
    async fn write_genres_in_tx(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        item_id: ItemId,
        genres: &[crate::metadata::ProviderGenre],
    ) -> Result<(), EnrichmentError> {
        // Clear old genre tags before writing new ones — prevents stale
        // entries from accumulating across re-enrichment runs.
        genre::clear_genres_for_item(&mut **tx, item_id.clone()).await?;

        if genres.is_empty() {
            return Ok(());
        }

        let now = crate::util::now_secs()?;

        // Normalize and deduplicate names.
        let names: Vec<String> = genres
            .iter()
            .map(|g| normalize_name(&g.name))
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();

        // 1. Batch-lookup existing genres by exact (lowercase) name.
        let existing = genre::find_by_names(&mut **tx, &names).await?;
        let existing_map: HashMap<&str, GenreId> = existing
            .iter()
            .map(|g| (g.name.as_str(), g.id.clone()))
            .collect();

        // 2. Determine which are new and batch-insert them.
        let new_names: Vec<&String> = names
            .iter()
            .filter(|n| !existing_map.contains_key(n.as_str()))
            .collect();

        let mut all_genre_ids: Vec<GenreId> = existing.iter().map(|g| g.id.clone()).collect();

        if !new_names.is_empty() {
            let new_genres: Vec<NewGenre> = new_names
                .iter()
                .map(|name| NewGenre {
                    name: (*name).clone(),
                    created_at: now,
                    updated_at: now,
                })
                .collect();
            let inserted = genre::insert_batch(&mut **tx, &new_genres).await?;
            all_genre_ids.extend(inserted.iter().map(|g| g.id.clone()));
        }

        // 3. Batch-tag the item with all genre IDs in one query.
        if !all_genre_ids.is_empty() {
            let tags: Vec<NewMediaItemGenre> = all_genre_ids
                .iter()
                .map(|genre_id| NewMediaItemGenre {
                    media_item_id: item_id.clone(),
                    genre_id: genre_id.clone(),
                    created_at: now,
                })
                .collect();
            genre::tag_items_batch(&mut **tx, &tags).await?;
        }

        Ok(())
    }

    #[allow(dead_code)]
    async fn write_cast_in_tx(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        item_id: ItemId,
        cast: &[crate::metadata::ProviderCastMember],
    ) -> Result<(), EnrichmentError> {
        // Clear old cast credits before writing new ones.
        person::clear_cast_for_item(&mut **tx, item_id.clone()).await?;

        if cast.is_empty() {
            return Ok(());
        }

        let now = crate::util::now_secs()?;

        // Normalize and deduplicate person names.
        let names: Vec<String> = cast
            .iter()
            .map(|m| normalize_name(&m.name))
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();

        // 1. Batch-lookup existing persons.
        let existing = person::find_by_names(&mut **tx, &names).await?;
        let existing_map: HashMap<&str, PersonId> = existing
            .iter()
            .map(|p| (p.name.as_str(), p.id.clone()))
            .collect();

        // 2. Determine which are new and batch-insert them.
        let new_names: Vec<&String> = names
            .iter()
            .filter(|n| !existing_map.contains_key(n.as_str()))
            .collect();

        let mut all_person_ids: HashMap<String, PersonId> = existing
            .iter()
            .map(|p| (p.name.clone(), p.id.clone()))
            .collect();

        if !new_names.is_empty() {
            let new_persons: Vec<NewPerson> = new_names
                .iter()
                .map(|name| NewPerson {
                    name: (*name).clone(),
                    provider_id: cast
                        .iter()
                        .find(|m| normalize_name(&m.name) == **name)
                        .and_then(|m| m.provider_id.clone()),
                    headshot_url: cast
                        .iter()
                        .find(|m| normalize_name(&m.name) == **name)
                        .and_then(|m| m.image_url.clone()),
                    created_at: now,
                    updated_at: now,
                })
                .collect();
            let inserted = person::insert_batch(&mut **tx, &new_persons).await?;
            for p in inserted {
                all_person_ids.insert(p.name.clone(), p.id);
            }
        }

        // 3. Batch-credit all cast members in one query.
        let credits: Vec<NewMediaItemCast> = cast
            .iter()
            .filter_map(|member| {
                let name = normalize_name(&member.name);
                all_person_ids.get(&name).map(|person_id| NewMediaItemCast {
                    media_item_id: item_id.clone(),
                    person_id: person_id.clone(),
                    character_name: member.character.clone(),
                    billing_order: member.order,
                    created_at: now,
                })
            })
            .collect();

        if !credits.is_empty() {
            person::credit_as_cast_batch(&mut **tx, &credits).await?;
        }

        Ok(())
    }

    #[allow(dead_code)]
    async fn write_crew_in_tx(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        item_id: ItemId,
        crew: &[crate::metadata::ProviderCrewMember],
    ) -> Result<(), EnrichmentError> {
        // Clear old crew credits before writing new ones.
        person::clear_crew_for_item(&mut **tx, item_id.clone()).await?;

        if crew.is_empty() {
            return Ok(());
        }

        let now = crate::util::now_secs()?;

        // Normalize and deduplicate person names.
        let names: Vec<String> = crew
            .iter()
            .map(|m| normalize_name(&m.name))
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();

        // 1. Batch-lookup existing persons.
        let existing = person::find_by_names(&mut **tx, &names).await?;
        let existing_map: HashMap<&str, PersonId> = existing
            .iter()
            .map(|p| (p.name.as_str(), p.id.clone()))
            .collect();

        // 2. Determine which are new and batch-insert them.
        let new_names: Vec<&String> = names
            .iter()
            .filter(|n| !existing_map.contains_key(n.as_str()))
            .collect();

        let mut all_person_ids: HashMap<String, PersonId> = existing
            .iter()
            .map(|p| (p.name.clone(), p.id.clone()))
            .collect();

        if !new_names.is_empty() {
            let new_persons: Vec<NewPerson> = new_names
                .iter()
                .map(|name| NewPerson {
                    name: (*name).clone(),
                    provider_id: crew
                        .iter()
                        .find(|m| normalize_name(&m.name) == **name)
                        .and_then(|m| m.provider_id.clone()),
                    headshot_url: crew
                        .iter()
                        .find(|m| normalize_name(&m.name) == **name)
                        .and_then(|m| m.image_url.clone()),
                    created_at: now,
                    updated_at: now,
                })
                .collect();
            let inserted = person::insert_batch(&mut **tx, &new_persons).await?;
            for p in inserted {
                all_person_ids.insert(p.name.clone(), p.id);
            }
        }

        // 3. Batch-credit all crew members in one query.
        let credits: Vec<NewMediaItemCrew> = crew
            .iter()
            .filter_map(|member| {
                let name = normalize_name(&member.name);
                all_person_ids.get(&name).map(|person_id| NewMediaItemCrew {
                    media_item_id: item_id.clone(),
                    person_id: person_id.clone(),
                    job: member.job.clone(),
                    created_at: now,
                })
            })
            .collect();

        if !credits.is_empty() {
            person::credit_as_crew_batch(&mut **tx, &credits).await?;
        }

        Ok(())
    }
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
        MatchProvider, ProviderMediaType, ProviderMetadata, ProviderSearchResult, RateLimit,
        StubProvider,
    };
    use crate::models::media_item;
    use crate::test_support;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;
    use std::time::Instant;
    use tempfile::TempDir;

    /// Create a library, insert a media item, and return both.
    async fn setup_library_with_item(
        pool: &SqlitePool,
        lib_type: LibraryType,
        dir: &TempDir,
        filename: &str,
    ) -> (models::Library, MediaItem) {
        let lib =
            test_support::seed_library(pool, &format!("test-{}", lib_type.as_str()), lib_type, "")
                .await;
        let t = lib.created_at;

        let file_path = dir.path().join(filename);
        std::fs::write(&file_path, b"test content").expect("write test file");
        let meta = std::fs::metadata(&file_path).expect("metadata");

        let item = media_item::insert(
            pool,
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
        let (pool, handle, _dir) = test_support::test_pool_with_actor().await;
        let dir = TempDir::new().expect("temp dir");

        let (_lib, _item) =
            setup_library_with_item(&pool, LibraryType::Movie, &dir, "Example Title (2010).mkv").await;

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
        let (pool, handle, _dir) = test_support::test_pool_with_actor().await;
        let dir = TempDir::new().expect("temp dir");

        // Use "Example Title" which matches 2 stub results (movie + TV).
        // No year in filename so the match remains ambiguous.
        let (_lib, item) =
            setup_library_with_item(&pool, LibraryType::Movie, &dir, "Example Title.mkv").await;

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
        let (pool, handle, _dir) = test_support::test_pool_with_actor().await;
        let dir = TempDir::new().expect("temp dir");

        // Use "Full Test Movie" which matches the stub-full record with genres/cast/crew.
        let (_lib, item) = setup_library_with_item(
            &pool,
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
    async fn already_enriched_item_is_skipped() {
        let (pool, handle, _dir) = test_support::test_pool_with_actor().await;
        let dir = TempDir::new().expect("temp dir");

        let (_lib, item) =
            setup_library_with_item(&pool, LibraryType::Movie, &dir, "Example Title (2010).mkv").await;

        // Pre-populate metadata with needs_review=false.
        media_metadata::upsert_from_provider(
            &pool,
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
        let (pool, handle, _dir) = test_support::test_pool_with_actor().await;
        let dir = TempDir::new().expect("temp dir");

        let (_lib, item) =
            setup_library_with_item(&pool, LibraryType::Tv, &dir, "Show.Name.S01E02.mkv").await;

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

        let (pool, handle, _dir) = test_support::test_pool_with_actor().await;
        let dir = TempDir::new().expect("temp dir");

        let t = test_support::now_secs();
        let lib = test_support::seed_library(&pool, "test-music", LibraryType::Music, "").await;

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
                &pool,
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
        let (pool, handle, _dir) = test_support::test_pool_with_actor().await;
        let dir = TempDir::new().expect("temp dir");

        let (_lib, item) =
            setup_library_with_item(&pool, LibraryType::Movie, &dir, "Example Title (2010).mkv").await;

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
        let (pool, handle, _dir) = test_support::test_pool_with_actor().await;
        let dir = TempDir::new().expect("temp dir");

        let (_lib, item) =
            setup_library_with_item(&pool, LibraryType::Tv, &dir, "Show.Name.S01E02.mkv").await;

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
        let (pool, handle, _dir) = test_support::test_pool_with_actor().await;
        let dir = TempDir::new().expect("temp dir");

        let (_lib, item) =
            setup_library_with_item(&pool, LibraryType::Movie, &dir, "Example Title (2010).mkv").await;

        // Pre-populate with needs_review=true.
        media_metadata::upsert_from_provider(
            &pool,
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
        let (pool, handle, _dir) = test_support::test_pool_with_actor().await;
        let dir = TempDir::new().expect("temp dir");

        let (_lib, item) =
            setup_library_with_item(&pool, LibraryType::Tv, &dir, "Show.Name.S01E02.mkv").await;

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
        let (pool, handle, _dir) = test_support::test_pool_with_actor().await;
        let dir = TempDir::new().expect("temp dir");

        let t = test_support::now_secs();
        let lib = test_support::seed_library(&pool, "test-cancel", LibraryType::Movie, "").await;

        // Insert three items under the same library.
        for i in 1..=3 {
            let file_path = dir.path().join(format!("Movie{}.mkv", i));
            std::fs::write(&file_path, b"test").expect("write");
            let meta = std::fs::metadata(&file_path).expect("metadata");
            media_item::insert(
                &pool,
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

    // ---- Parental controls (MAR-034) ----

    #[tokio::test]
    async fn enrich_item_rejects_restricted_items() {
        let (pool, handle, _dir) = test_support::test_pool_with_actor().await;
        let dir = TempDir::new().expect("temp dir");
        let (_lib, item) =
            setup_library_with_item(&pool, LibraryType::Movie, &dir, "Example Title (2010).mkv").await;

        // Give the item an R rating.
        media_metadata::insert(
            &pool,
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

        let (pool, handle, _dir) = test_support::test_pool_with_actor().await;
        let dir = TempDir::new().expect("temp dir");
        let lib = test_support::seed_library(&pool, "concurrent-lib", LibraryType::Movie, "").await;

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
            let item = test_support::seed_media_item(&pool, &lib.id, filename.as_str()).await;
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

        let (pool, handle, _dir) = test_support::test_pool_with_actor().await;
        let dir = TempDir::new().expect("temp dir");
        let lib = test_support::seed_library(&pool, "timeout-lib", LibraryType::Movie, "").await;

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
        test_support::seed_media_item(&pool, &lib.id, "Timeout Movie (2020).mkv").await;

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

        let (pool, handle, _dir) = test_support::test_pool_with_actor().await;
        let dir = TempDir::new().expect("temp dir");
        let lib = test_support::seed_library(&pool, "pool-test-lib", LibraryType::Movie, "").await;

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
            let item = test_support::seed_media_item(&pool, &lib.id, filename.as_str()).await;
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
        let (pool, handle, _dir) = test_support::test_pool_with_actor().await;
        let dir = TempDir::new().unwrap();
        let lib = test_support::seed_library(&pool, "gen-reset", LibraryType::Movie, "").await;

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
            let item = test_support::seed_media_item(&pool, &lib.id, filename.as_str()).await;
            old_ids.push(item.id);
        }
        for i in 0..2 {
            let filename = format!("New {i} (2020).mkv");
            let path = dir.path().join(&filename);
            std::fs::write(&path, b"new").unwrap();
            let item = test_support::seed_media_item(&pool, &lib.id, filename.as_str()).await;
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
        let (pool, handle, _dir) = test_support::test_pool_with_actor().await;
        let dir = TempDir::new().unwrap();
        let lib = test_support::seed_library(&pool, "total-stable", LibraryType::Movie, "").await;

        // Seed 3 items.
        let mut item_ids = Vec::new();
        for i in 0..3 {
            let filename = format!("Item {i} (2020).mkv");
            let path = dir.path().join(&filename);
            std::fs::write(&path, b"data").unwrap();
            let item = test_support::seed_media_item(&pool, &lib.id, filename.as_str()).await;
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

    /// Verifies that when two libraries share the same pool, progress
    /// events report per-library counts — not pool-wide totals.
    #[tokio::test]
    async fn per_library_counters_are_independent() {
        let (pool, handle, _dir) = test_support::test_pool_with_actor().await;
        let dir_a = TempDir::new().unwrap();
        let dir_b = TempDir::new().unwrap();
        let lib_a = test_support::seed_library(&pool, "lib-a", LibraryType::Movie, "").await;
        let lib_b = test_support::seed_library(&pool, "lib-b", LibraryType::Movie, "").await;

        // Seed 2 items for lib A, 3 items for lib B.
        let mut ids_a = Vec::new();
        let mut ids_b = Vec::new();
        for i in 0..2 {
            let f = format!("A{i}.mkv");
            std::fs::write(dir_a.path().join(&f), b"a").unwrap();
            ids_a.push(test_support::seed_media_item(&pool, &lib_a.id, &f).await.id);
        }
        for i in 0..3 {
            let f = format!("B{i}.mkv");
            std::fs::write(dir_b.path().join(&f), b"b").unwrap();
            ids_b.push(test_support::seed_media_item(&pool, &lib_b.id, &f).await.id);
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
        let (pool, handle, _dir) = test_support::test_pool_with_actor().await;
        let lib = test_support::seed_library(&pool, "TV", LibraryType::Tv, "").await;
        let t = test_support::now_secs();

        // Pre-create a show with no metadata.
        let show = tv_show::insert(
            &pool,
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
        let _season = tv_season::insert(
            &pool,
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
