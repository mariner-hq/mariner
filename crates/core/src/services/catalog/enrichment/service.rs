//! Enrichment service.

use super::*;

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
    /// Local artwork cache — when present, freshly enriched items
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

    /// Attach the local artwork cache for post-enrichment prefetch.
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
        // it immediately, and so `max_concurrent` (needed by `active`/the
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
        // `!active` and reset each other's counters.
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
        let parsed = match parse_filename(Path::new(&item.path), &library_type) {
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

        // 6. Warm the local artwork cache — lenient and async.
        self.spawn_image_prefetch(ImagePrefetchOwner::Item(item_id));

        Ok(())
    }

    /// Route one scan-driven item to the right write path:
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
    /// generic upsert command: `ON CONFLICT(media_item_id)` so a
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

    /// Meta-search across every configured match provider for a media type —
    /// the non-admin request dialog's search step. Returns a bounded,
    /// deduped shortlist tagged with each hit's provider.
    pub async fn search_candidates(
        &self,
        query: &str,
        library_type: LibraryType,
    ) -> Result<Vec<ProviderCandidate>, EnrichmentError> {
        self.gateway
            .search_candidates(query, &library_type)
            .await
            .map_err(EnrichmentError::Gateway)
    }

    /// Fetch the lightweight display summary for a selected provider
    /// candidate — the request create step. Deliberately avoids the full
    /// detail fetch's credits/people fan-out, which can take seconds.
    pub async fn fetch_candidate_summary(
        &self,
        provider: &str,
        provider_id: &str,
        library_type: LibraryType,
    ) -> Result<ProviderMetadata, EnrichmentError> {
        self.gateway
            .fetch_provider_summary(provider, provider_id, &library_type)
            .await
            .map_err(EnrichmentError::Gateway)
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
        let parsed = parse_filename(Path::new(&item.path), &library_type).unwrap_or_else(|| {
            ParsedFilename {
                title: String::new(),
                year: None,
                season: None,
                episodes: vec![],
                album_hint: None,
                artist_hint: None,
                track_number: None,
            }
        });

        let metadata = self
            .gateway
            .fetch_provider_details(provider, provider_id, &library_type)
            .await
            .map_err(EnrichmentError::Gateway)?;

        // Movies route through `EnrichItemFull` — the no-waste path that also
        // seeds provider ids + persists the full field set + trailers. TV/music
        // keep the classic `EnrichItem` (they need item linkage). Both are
        // awaited the same way and yield ``.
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

        // Warm the local artwork cache — lenient and async; the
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
                // Warm the local artwork cache — lenient and async.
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
    ///  Resolves the show's metadata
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
                // Warm the local artwork cache — lenient and async.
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
    /// full no-waste metadata set: `status`/`tagline`/`budget`/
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

        let parsed = match parse_filename(Path::new(&item.path), &library_type) {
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
        // NFO-first check: if a co-located.nfo file exists, use it.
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
