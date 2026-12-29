//! Enrichment service.

use super::*;
use crate::services::QueueService;

/// Older releases removed a second extension. Only accept that fallback
/// when the media file is the sole possible owner in its directory.
pub(super) async fn sidecar(path: &str) -> Result<Option<std::path::PathBuf>, EnrichmentError> {
    let path = Path::new(path);
    let exact = mariner_providers::nfo_path_for(path);
    let io = |e: std::io::Error| EnrichmentError::Nfo(NfoError::IoError(e.to_string()));
    if tokio::fs::try_exists(&exact).await.map_err(io)? {
        return Ok(Some(exact));
    }
    let legacy = path.with_extension("").with_extension("nfo");
    if legacy == exact || !tokio::fs::try_exists(&legacy).await.map_err(io)? {
        return Ok(None);
    }
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut entries = tokio::fs::read_dir(parent).await.map_err(io)?;
    let mut found = false;
    while let Some(entry) = entries.next_entry().await.map_err(io)? {
        let other = entry.path();
        if other.file_name() == path.file_name() {
            found = true;
            continue;
        }
        let Some(ext) = other.extension().and_then(|ext| ext.to_str()) else {
            continue;
        };
        if [LibraryType::Tv, LibraryType::Music]
            .into_iter()
            .any(|kind| {
                crate::scanner::matching_extensions(kind)
                    .iter()
                    .any(|e| e.eq_ignore_ascii_case(ext))
            })
            && (other.with_extension("nfo").file_name() == legacy.file_name()
                || other.with_extension("").with_extension("nfo").file_name() == legacy.file_name())
        {
            return Ok(None);
        }
    }
    Ok(found.then_some(legacy))
}

async fn has_sidecar(path: &str) -> Result<bool, EnrichmentError> {
    Ok(sidecar(path).await?.is_some())
}

fn nfo_owner() -> EnrichmentError {
    ModelError::InvalidFieldValue {
        field_name: "provider".into(),
        message: "Local NFO metadata owns this match. Update the NFO first.".into(),
    }
    .into()
}

/// Turns a freshly-scanned, metadata-less media_item into a fully populated one.
///
/// Production scans use [`EnrichmentWorkerPool`]; `enrich_library` is for tests.
#[derive(Clone)]
pub struct EnrichmentService {
    pool: SqlitePool,

    gateway: GatewayHandle,

    queue: Arc<EnrichmentQueue>,
    events: EventBus,
    per_item_timeout: Duration,
    pub max_concurrent: usize,
    /// The spawned worker pool — populated by [`spawn_pool`]. Every task submission,
    /// including on-demand show enrichment, goes through `EnrichmentWorkerPool::enqueue`
    /// so `pending_shows` accounting stays symmetric.
    worker_pool: Arc<Mutex<Option<EnrichmentWorkerPool>>>,
    write_actor: WriteActorHandle,
    /// Local artwork cache: when present, freshly enriched items prefetch their
    /// poster/backdrop so first render is offline-safe. Lenient — a slow or failed
    /// fetch never delays enrichment.
    image_prefetch: Option<ImageService>,
    /// The durable on-demand queue. Shared through an `Arc` so the registry's
    /// job-handler clone becomes queue-aware when boot attaches it after the
    /// registry is built.
    job_queue: Arc<std::sync::OnceLock<QueueService>>,
    refresh_config: crate::config::MetadataRefreshConfig,
    config_store: Option<Arc<crate::config_store::ConfigStore>>,
}

impl EnrichmentService {
    pub(super) fn event_bus(&self) -> &EventBus {
        &self.events
    }

    pub(super) async fn checked_episodes(
        &self,
        show_id: &ShowId,
    ) -> Result<mariner_db::write_actor::CheckedEpisodes, EnrichmentError> {
        let mut checked = HashMap::new();
        for item in media_item::find_by_show_id(&self.pool, show_id.clone()).await? {
            let protected = has_sidecar(&item.path).await?;
            checked.insert(
                item.id,
                mariner_db::write_actor::CheckedEpisode {
                    path: item.path,
                    season_id: item.season_id,
                    number: item.episode_number,
                    protected,
                },
            );
        }
        Ok(checked)
    }
    // Filename search can still return the old match on a later scan. Do not
    // let that candidate append relationships to a verified identity.
    async fn accepts_candidate(
        &self,
        item_id: &ItemId,
        candidate: &ProviderMetadata,
    ) -> Result<bool, EnrichmentError> {
        if candidate.provider == "nfo" {
            return Ok(true);
        }
        let row =
            media_metadata::find_optional_by_media_item_id(&self.pool, item_id.clone()).await?;
        Ok(row.is_none_or(|row| {
            row.provider.as_deref() != Some("nfo")
                && (row.needs_review
                    || row.provider.as_deref() == Some("fallback")
                    || (row.provider.as_deref() == Some(&candidate.provider)
                        && row.provider_id.as_deref() == Some(&candidate.provider_id)))
        }))
    }

    async fn item_ticket(
        &self,
        item: &media_item::MediaItemWithLibrary,
    ) -> Result<mariner_db::write_actor::MatchTicket, EnrichmentError> {
        if let Some(season) = &item.season_id {
            let season = tv_season::find_by_id(&self.pool, season.clone()).await?;
            Ok(self.write_actor.match_ticket(season.show_id.as_str()).await)
        } else {
            Ok(self.write_actor.match_ticket(item.id.as_str()).await)
        }
    }
    pub fn new(
        pool: SqlitePool,
        gateway: impl Into<GatewayHandle>,
        events: EventBus,
        write_actor: WriteActorHandle,
    ) -> Self {
        Self {
            pool,
            gateway: gateway.into(),
            queue: Arc::new(EnrichmentQueue::new(1)),
            events,
            per_item_timeout: Duration::from_secs(120),
            max_concurrent: 1,
            worker_pool: Arc::new(Mutex::new(None)),
            write_actor,
            image_prefetch: None,
            job_queue: Arc::new(std::sync::OnceLock::new()),
            refresh_config: crate::config::MetadataRefreshConfig::default(),
            config_store: None,
        }
    }

    /// Attach the durable on-demand queue. The registry's executor and the API
    /// service share this cell, so producers and the handler observe one queue.
    pub fn with_queue(self, queue: QueueService) -> Self {
        if self.job_queue.set(queue).is_err() {
            tracing::warn!("enrichment job queue is already attached; keeping the first");
        }
        self
    }

    /// Whether boot attached the durable queue. A false value is a wiring bug:
    /// every admin enrichment entry point returns 503 until it is fixed.
    pub fn has_queue(&self) -> bool {
        self.job_queue.get().is_some()
    }

    /// `None` until the binary attaches the queue at boot.
    pub(super) fn job_queue(&self) -> Option<&QueueService> {
        self.job_queue.get()
    }

    /// A snapshot of the provider gateway, for bulk preview resolution.
    pub(super) fn gateway(&self) -> Arc<Gateway> {
        self.gateway.snapshot()
    }

    /// The per-item bound shared by the scan bulk loop and the queued job.
    pub(super) fn per_item_timeout(&self) -> Duration {
        self.per_item_timeout
    }

    /// The same pool the enrichment writes go through, so handler queries see them.
    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    /// Remaining metadata gaps for a show after a manual apply, so the admin learns
    /// what still needs work without re-checking the health page.
    pub async fn show_remaining_gaps(
        &self,
        show_id: &ShowId,
    ) -> Result<mariner_db::models::tv_show::ShowMetadataGaps, EnrichmentError> {
        tv_show::show_metadata_gaps(&self.pool, show_id, tv_show::APPLY_GAPS_PATH_LIMIT)
            .await
            .map_err(EnrichmentError::Repository)
    }

    pub fn with_image_prefetch(mut self, service: ImageService) -> Self {
        self.image_prefetch = Some(service);
        self
    }

    pub fn with_refresh_config(mut self, config: crate::config::MetadataRefreshConfig) -> Self {
        self.refresh_config = config;
        self
    }

    pub fn with_config_store(mut self, store: Arc<crate::config_store::ConfigStore>) -> Self {
        self.config_store = Some(store);
        self
    }

    pub(super) fn current_refresh_policy(&self) -> crate::config::MetadataRefreshConfig {
        if let Some(store) = &self.config_store {
            return store.effective().metadata_refresh;
        }
        self.refresh_config.clone()
    }

    pub(super) fn write_actor_handle(&self) -> &WriteActorHandle {
        &self.write_actor
    }
    /// Effective content/matching language for a library: its stored language
    /// or the server-wide metadata-language fallback, normalized to an ISO
    /// 639-1 base code (English when the configured value is invalid).
    pub(super) async fn resolved_library_language(&self, library_id: &LibraryId) -> String {
        let fallback = self
            .config_store
            .as_ref()
            .map(|store| store.effective().enrichment.metadata_language.clone())
            .unwrap_or_else(|| "en-US".to_owned());
        let fallback = mariner_types::normalize_language(&fallback).unwrap_or_else(|| "en".into());
        match mariner_db::models::library::find_by_id(&self.pool, library_id.clone()).await {
            Ok(lib) => lib.language.unwrap_or(fallback),
            Err(_) => fallback,
        }
    }

    /// Best-effort prefetch of an owner's poster + backdrop: fire-and-forget,
    /// bounded by the image service's semaphore, failures only logged.
    pub(super) fn spawn_image_prefetch(&self, owner: ImagePrefetchOwner) {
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
        gateway: impl Into<GatewayHandle>,
        events: EventBus,
        write_actor: WriteActorHandle,
    ) -> Self {
        Self::new(pool, gateway, events, write_actor)
    }

    pub fn with_per_item_timeout(mut self, secs: u64) -> Self {
        self.per_item_timeout = Duration::from_secs(secs);
        self
    }

    pub fn with_max_concurrent(mut self, max_concurrent: usize) -> Self {
        self.queue = Arc::new(EnrichmentQueue::new(max_concurrent));
        self.max_concurrent = max_concurrent;
        self
    }

    /// Spawn the background worker pool that processes enrichment tasks.
    ///
    /// The channel is bounded at `4× max_concurrent` so a huge first scan backpressures
    /// instead of buffering; the pool on `self` lets API handlers enqueue through it.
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

        // Build the handle before spawning so `enqueue_show` can route through it.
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
            // Cloned for the panic paths: a panicked final task still writes the completion status.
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

                    // Item tasks are generation-gated to discard stale tasks from a previous
                    // scan; show tasks are never gated — `enrich_show` exits early on its own.
                    let c = enrichment_counters_for(&counters, &lid);
                    if matches!(task, EnrichmentTask::Item { .. })
                        && generation != c.generation.load(Ordering::Relaxed)
                    {
                        // A newer scan reset counters and zeroed pending_tasks;
                        // an old task must not decrement the new run's count.
                        continue;
                    }
                    if c.cancel_requested.load(Ordering::Relaxed) {
                        if matches!(task, EnrichmentTask::Show { .. }) {
                            note_show_finished_for(&counters, &lid);
                        }
                        let _ =
                            c.pending_tasks
                                .try_update(Ordering::Relaxed, Ordering::Relaxed, |v| {
                                    Some(v.saturating_sub(1))
                                });
                        maybe_finalize(&counters, &lid, &write_actor, &events).await;
                        continue;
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
                                // The show arm runs the no-waste full-harvest path from one
                                // resolution; the 4× timeout keeps a wedged provider from holding
                                // the worker and the run's `pending_shows` gate forever.
                                let timed = tokio::time::timeout(
                                    svc.per_item_timeout.saturating_mul(4),
                                    svc.enrich_show_full(show_id.clone()),
                                )
                                .await;
                                let c = enrichment_counters_for(&counters, &lid2);
                                match timed {
                                    Ok(Ok(res)) => {
                                        // Surface episodes written: a TV-only run has zeros in
                                        // the item counters, so the episode count is its signal.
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

                        // Show tasks publish their own progress tick so a TV-only run reports live
                        // episode progress; `done`/`total` stay on the item counters.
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

                        // Only item tasks feed the progress counters: a library with 117 items + 3
                        // shows reports 117/117, not 120.
                        if matches!(task, EnrichmentTask::Item { .. }) {
                            let c = enrichment_counters_for(&counters, &lid2);
                            let prev = c.total_processed.fetch_add(1, Ordering::Relaxed);
                            let tp = prev + 1;
                            let total = c.enqueued_total.load(Ordering::Relaxed);

                            let interval = crate::util::progress_interval(tp);
                            if tp.is_multiple_of(interval) || tp >= total {
                                // Only the terminal event clones the failure list: cloning it
                                // per tick is O(n²) in failures, and `failed` carries the count.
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

                        // Every completion path funnels through here (item arm, show
                        // arm, both panic arms), so a run is never left at 'running'.
                        match &task {
                            EnrichmentTask::Show { .. } => {
                                note_show_finished_for(&counters, &lid2);
                            }
                            EnrichmentTask::Item { .. } => {}
                        }
                        let _ = enrichment_counters_for(&counters, &lid2)
                            .pending_tasks
                            .try_update(Ordering::Relaxed, Ordering::Relaxed, |v| {
                                Some(v.saturating_sub(1))
                            });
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
                                let _ = c.pending_tasks.try_update(
                                    Ordering::Relaxed,
                                    Ordering::Relaxed,
                                    |v| Some(v.saturating_sub(1)),
                                );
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
                                // A panicked show task must still count as finished, or the run
                                // sticks at 'running' until a restart (`pending_shows` stays up).
                                note_show_finished_for(&counters, &lid);
                                let _ = enrichment_counters_for(&counters, &lid)
                                    .pending_tasks
                                    .try_update(Ordering::Relaxed, Ordering::Relaxed, |v| {
                                        Some(v.saturating_sub(1))
                                    });
                                maybe_finalize(&counters, &lid, &write_actor, &events).await;
                            }
                        }
                    }
                }
            });
        }

        pool
    }

    /// Enqueue a show — and every episode still missing enrichment — through the worker
    /// pool; the admin's "enrich this TV show" flow.
    ///
    /// A **single** [`EnrichmentTask::Show`] suffices: show enrichment writes the whole
    /// tree in bounded chunks, so per-episode `Item` tasks would only repeat the same searches.
    /// A standalone trigger starts a tracked `running` run (library busy → 409 for a
    /// concurrent scan); an active run simply gets the task appended.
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

        let tasks: Vec<EnrichmentTask> = vec![EnrichmentTask::Show {
            show_id: show.id.clone(),
            library_id: library_id.clone(),
        }];

        // Start a tracked run for a standalone admin trigger, or append to an in-flight
        // scan without resetting its counters. The start sequence is serialized per
        // library so two concurrent triggers can't both reset each other.
        let start_lock = pool.run_start_lock(&library_id);
        let _start_guard = start_lock.lock().await;
        if !pool.active(&library_id) {
            pool.note_run_started(&library_id);
            // Show-only run: the persisted item total stays 0, so finalization writes done(0,0,0).
            self.write_enrichment_running(&library_id, 0).await;

            // Enqueue after starting the run: if the channel is closed nothing was queued,
            // so revert rather than leave the library stuck `running` with no finalizer.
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
            // Leave the persisted item total untouched so `maybe_finalize`'s guard still matches.
            pool.enqueue(tasks).await?;
            tracing::info!(
                %library_id,
                show_id = %show.id,
                "admin: enqueued show enrichment (appended to active run)"
            );
            Ok(())
        }
    }

    /// Stamp the pipeline `running` with an enqueue-snapshot item total; show tasks ride on
    /// the in-memory `pending_shows` counter, so the persisted total is the item count.
    async fn write_enrichment_running(&self, library_id: &LibraryId, item_total: i64) {
        let (tx, rx) = oneshot::channel();
        let Ok(_) = self
            .write_actor
            .send_low(WriteCommand::GenericUpdate {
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
            })
            .await
        else {
            tracing::error!(%library_id, "failed to stamp enrichment running (show flow)");
            return;
        };
        let _ = rx.await;
    }

    /// Revert a `running` stamp to `idle` after a run-start enqueue failed — nothing
    /// is queued, so the pool never finalizes it.
    async fn write_enrichment_idle(&self, library_id: &LibraryId) {
        let (tx, rx) = oneshot::channel();
        let Ok(_) = self
            .write_actor
            .send_low(WriteCommand::GenericUpdate {
                table: TableName::Libraries,
                set_columns: vec!["enrichment_status", "enrichment_total"],
                set_values: vec![SqlValue::text("idle"), SqlValue::integer(0)],
                filter_columns: vec!["id"],
                filter_values: vec![SqlValue::text(library_id.as_str())],
                reply: tx,
            })
            .await
        else {
            tracing::error!(%library_id, "failed to revert enrichment to idle (show flow)");
            return;
        };
        let _ = rx.await;
    }

    /// Enrich a single media item's metadata (probing is [`ProbeService`]'s job). Network
    /// I/O is gated through the rate-limiting queue, writes go through the WriteActor, and
    /// a `restriction` rejects restricted items with 404.
    pub async fn enrich_item(
        &self,
        item_id: ItemId,
        restriction: Option<&ContentRestriction>,
    ) -> Result<(), EnrichmentError> {
        assert_item_viewable(&self.pool, restriction, item_id.clone()).await?;

        let item = media_item::find_with_library_by_id(&self.pool, item_id.clone()).await?;
        if let Some(season) = &item.season_id {
            return self.enrich_linked_episode(&item, season).await.map(|_| ());
        }
        let ticket = self.item_ticket(&item).await?;
        let library_id = item.library_id;
        let library_type = LibraryType::from_str(&item.library_type).map_err(|_| {
            EnrichmentError::Repository(ModelError::InvalidLibraryType(item.library_type.clone()))
        })?;

        let parsed = match parse_filename(Path::new(&item.path), &library_type) {
            Some(parsed) => parsed,
            None => {
                // Unparseable name: still surface the file stem as the title so the item never
                // shows a bare id; the item is still reported as a failure.
                let stem = Path::new(&item.path)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .map(|s| s.to_owned())
                    .unwrap_or_else(|| item.path.clone());
                let _ = self.note_fallback_title(item_id.clone(), stem, false).await;
                return Err(EnrichmentError::UnparseableFilename(item.path.clone()));
            }
        };

        let language = self.resolved_library_language(&library_id).await;
        // NFO first, then network providers — gated through the rate-limiting queue so
        // concurrent callers serialise on network I/O.
        let resolve = {
            let this = self.clone();
            let path = item.path.clone();
            let parsed = parsed.clone();
            let lt = library_type;
            let language = language.clone();
            self.queue
                .run(move || {
                    let this = this.clone();
                    let path = path.clone();
                    let parsed = parsed.clone();
                    let language = language.clone();
                    async move {
                        this.resolve_metadata_by_path(&path, &parsed, &lt, &language)
                            .await
                    }
                })
                .await
        };
        // On any failure write a best-effort filename-title fallback before reporting the
        // failure; an ambiguous match flags that row for review, never a maybe-wrong match.
        let _lease = ticket.commit().await?;
        let provider_metadata = match resolve {
            Ok(resolved) => resolved,
            Err(e) => {
                let ambiguous = Self::is_ambiguous(&e);
                let preserved = self
                    .note_fallback_title(item_id.clone(), parsed.title.clone(), ambiguous)
                    .await;
                return Err(Self::failed_enrichment(e, preserved));
            }
        };

        if !self.accepts_candidate(&item_id, &provider_metadata).await? {
            return Ok(());
        }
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
            .await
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

        self.events
            .publish(&ItemMetadataUpdated {
                item_id: item_id.clone(),
                provider: provider_metadata.provider.clone(),
            })
            .await;

        self.spawn_image_prefetch(ImagePrefetchOwner::Item(item_id));

        Ok(())
    }

    /// Route one scan-driven item: movies take the no-waste `enrich_item_full`, music and
    /// lone TV episodes the classic `enrich_item` for its linkage.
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

    /// Best-effort: write a bare filename-title row so a failed item shows its file name
    /// instead of a bare id; a later successful enrich replaces it. `needs_review` routes
    /// an AMBIGUOUS match to the health page's review bucket. Returns `true` when an
    /// existing verified row was preserved (the fallback write was skipped).
    async fn note_fallback_title(
        &self,
        item_id: ItemId,
        title: String,
        needs_review: bool,
    ) -> bool {
        match media_metadata::upsert_fallback_title(
            &self.write_actor,
            item_id.clone(),
            title,
            needs_review,
        )
        .await
        {
            Ok(true) => false,
            Ok(false) => {
                tracing::info!(
                    id = %item_id,
                    "fallback title skipped: verified metadata preserved"
                );
                true
            }
            Err(e) => {
                tracing::debug!(id = %item_id, error = %e, "fallback title write failed");
                false
            }
        }
    }

    /// Keep the provider failure, but name the reason when its fallback write was
    /// blocked by a verified row so single-item and bulk runs surface the skip.
    fn failed_enrichment(error: EnrichmentError, preserved: bool) -> EnrichmentError {
        if preserved {
            EnrichmentError::VerifiedMetadataPreserved(error.to_string())
        } else {
            error
        }
    }

    /// True when the failure was an ambiguous match, which gets a needs-review fallback row.
    fn is_ambiguous(e: &EnrichmentError) -> bool {
        matches!(e, EnrichmentError::Gateway(GatewayError::Ambiguous))
    }

    /// The match-provider display names configured on this server — the health page picker.
    pub fn provider_names(&self) -> Vec<String> {
        self.gateway.snapshot().match_provider_names()
    }

    /// The default (first-configured) match provider for a library type — the preselect.
    pub fn default_provider_for(&self, library_type: &LibraryType) -> Option<String> {
        self.gateway.snapshot().default_provider_for(library_type)
    }

    /// Raw search against one named provider for an item, returning every
    /// candidate — the gateway's auto-selection is bypassed.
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
        let language = self.resolved_library_language(&item.library_id).await;
        let gateway = self.gateway.snapshot();
        gateway
            .search_provider_with_language(provider, query, &library_type, &language)
            .await
            .map_err(EnrichmentError::Gateway)
    }

    /// Raw search against one named provider for a whole TV show. The show is
    /// loaded first so a bad `show_id` is a 404 before any provider call.
    pub async fn search_provider_for_show(
        &self,
        show_id: ShowId,
        provider: &str,
        query: &str,
    ) -> Result<Vec<ProviderSearchResult>, EnrichmentError> {
        let show = tv_show::find_by_id(&self.pool, show_id).await?;
        let language = self.resolved_library_language(&show.library_id).await;
        let gateway = self.gateway.snapshot();
        gateway
            .search_provider_with_language(provider, query, &LibraryType::Tv, &language)
            .await
            .map_err(EnrichmentError::Gateway)
    }

    /// Apply a provider entry (by provider id) to an item — the manual-resolve
    /// confirm step, so `needs_review` is always cleared.
    pub async fn apply_provider_metadata(
        &self,
        item_id: ItemId,
        provider: &str,
        provider_id: &str,
    ) -> Result<(), EnrichmentError> {
        self.with_target_deadline(self.admit_item_match(item_id, provider, provider_id))
            .await?
            .await
    }

    /// Once the send succeeds, dropping the receiver cannot cancel the write.
    /// Direct and bulk Apply both time out only through admission.
    async fn admit_item_match(
        &self,
        item_id: ItemId,
        provider: &str,
        provider_id: &str,
    ) -> Result<impl Future<Output = Result<(), EnrichmentError>>, EnrichmentError> {
        let item = media_item::find_with_library_by_id(&self.pool, item_id.clone()).await?;
        let library_type = LibraryType::from_str(&item.library_type).map_err(|_| {
            EnrichmentError::Repository(ModelError::InvalidLibraryType(item.library_type.clone()))
        })?;

        let parsed = parse_filename(Path::new(&item.path), &library_type);
        let ticket = self.item_ticket(&item).await?;
        if has_sidecar(&item.path).await?
            || media_metadata::find_optional_by_media_item_id(&self.pool, item_id.clone())
                .await?
                .is_some_and(|row| row.provider.as_deref() == Some("nfo"))
        {
            return Err(nfo_owner());
        }

        let language = self.resolved_library_language(&item.library_id).await;
        let gateway = self.gateway.snapshot();
        let mut metadata = gateway
            .fetch_replacement(provider, provider_id, &library_type, &language)
            .await
            .map_err(EnrichmentError::Gateway)?;

        metadata.needs_review = false;
        // The command owns the complete snapshot; the event only needs its source.
        let provider = metadata.provider.clone();
        let lease = ticket.commit().await?;
        if has_sidecar(&item.path).await? {
            return Err(nfo_owner());
        }
        let (reply, rx) = oneshot::channel();
        self.write_actor
            .send_low(WriteCommand::ReplaceItemMatch {
                lease,
                item,
                metadata,
                parsed,
                library_type,
                reply,
            })
            .await
            .map_err(show_write_error)?;
        Ok(async move {
            rx.await
                .map_err(|_| ModelError::WriteUnavailable("write actor disconnected".into()))?
                .map_err(ModelError::from)?;

            // The write already committed, so a slow CDN must not delay the item.
            self.spawn_image_prefetch(ImagePrefetchOwner::Item(item_id.clone()));

            self.events
                .publish(&ItemMetadataUpdated { item_id, provider })
                .await;

            Ok(())
        })
    }

    /// Fetch before replacing the entire match in one writer transaction.
    pub async fn apply_provider_metadata_for_show(
        &self,
        show_id: ShowId,
        provider: &str,
        provider_id: &str,
    ) -> Result<mariner_db::write_actor::EnrichShowFullResult, EnrichmentError> {
        self.with_target_deadline(self.admit_show_match(show_id, provider, provider_id))
            .await?
            .await
    }

    async fn admit_show_match(
        &self,
        show_id: ShowId,
        provider: &str,
        provider_id: &str,
    ) -> Result<
        impl Future<Output = Result<mariner_db::write_actor::EnrichShowFullResult, EnrichmentError>>,
        EnrichmentError,
    > {
        let ticket = self.write_actor.match_ticket(show_id.as_str()).await;
        let show = tv_show::find_by_id(&self.pool, show_id.clone()).await?;
        if show.provider.as_deref() == Some("nfo") {
            return Err(nfo_owner());
        }
        let library_id = show.library_id;

        let language = self.resolved_library_language(&library_id).await;
        let gateway = self.gateway.snapshot();
        let mut metadata = gateway
            .fetch_replacement(provider, provider_id, &LibraryType::Tv, &language)
            .await
            .map_err(EnrichmentError::Gateway)?;

        metadata.needs_review = false;
        let checked = self.checked_episodes(&show_id).await?;
        let lease = ticket.commit().await?;
        let (reply, rx) = oneshot::channel();
        self.write_actor
            .send_low(WriteCommand::ReplaceShowMatch {
                lease,
                show_id: show_id.clone(),
                library_id,
                metadata,
                checked,
                reply,
            })
            .await
            .map_err(show_write_error)?;
        Ok(async move {
            let res = rx
                .await
                .map_err(|_| ModelError::WriteUnavailable("write actor disconnected".into()))?
                .map_err(ModelError::from)?;
            self.spawn_image_prefetch(ImagePrefetchOwner::Show(show_id));
            Ok(res)
        })
    }
    /// Search providers using the show's title, then populate poster_url, overview, year,
    /// content_rating and each season's name.
    ///
    /// Idempotent: returns immediately when the show has poster metadata and every season
    /// is named, avoiding redundant provider calls on re-scans.
    pub async fn enrich_show(&self, show_id: ShowId) -> Result<(), EnrichmentError> {
        let ticket = self.write_actor.match_ticket(show_id.as_str()).await;
        let show = tv_show::find_by_id(&self.pool, show_id.clone()).await?;
        if show.provider_id.is_some() || show.provider.as_deref() == Some("nfo") {
            return Ok(());
        }

        // Early exit when the show has poster metadata and every season has a name. Season
        // `poster_url` is deliberately excluded — providers routinely omit it, which would
        // leave a show perpetually un-enrichable.
        if show.poster_url.is_some() {
            let seasons = tv_season::find_by_show_id(&self.pool, show.id.clone()).await?;
            if seasons.iter().all(|s| s.name.is_some()) {
                return Ok(());
            }
        }

        let parsed = ParsedFilename {
            title: show.title.clone(),
            year: show.year,
            season: None,
            episodes: vec![],
            album_hint: None,
            artist_hint: None,
            track_number: None,
        };

        let language = self.resolved_library_language(&show.library_id).await;
        let gateway = self.gateway.snapshot();
        let metadata = gateway
            .resolve_with_language(&parsed, &LibraryType::Tv, &language)
            .await
            .map_err(EnrichmentError::Gateway)?;

        let _lease = ticket.commit().await?;
        let (tx, rx) = oneshot::channel();
        self.write_actor
            .send_low(WriteCommand::EnrichShow {
                show_id: show.id,
                metadata,
                reply: tx,
            })
            .await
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

    /// Enrich a TV show AND its full season → episode subtree in one pass: resolve the show's
    /// metadata, then persist the show and bounded episode chunks (NFO- and
    /// override-preserving), record provider ids and persist trailers. Returns the
    /// write counts so callers report progress without inflating the per-item ratio.
    pub async fn enrich_show_full(
        &self,
        show_id: ShowId,
    ) -> Result<EnrichShowFullResult, EnrichmentError> {
        let ticket = self.write_actor.match_ticket(show_id.as_str()).await;
        let show = tv_show::find_by_id(&self.pool, show_id.clone()).await?;
        if show.provider.as_deref() == Some("nfo") {
            return Ok(EnrichShowFullResult::default());
        }
        let library_id = show.library_id.clone();

        // Prefer the show's stored canonical provider id; fall back to a title search
        // for shows that have never been resolved (mirrors `enrich_show`).
        let language = self.resolved_library_language(&library_id).await;
        let gateway = self.gateway.snapshot();
        let metadata = if let (Some(provider), Some(pid)) = (&show.provider, &show.provider_id) {
            gateway
                .fetch_provider_details_with_language(provider, pid, &LibraryType::Tv, &language)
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

            gateway
                .resolve_with_language(&parsed, &LibraryType::Tv, &language)
                .await
                .map_err(EnrichmentError::Gateway)?
        };

        let _lease = ticket.commit().await?;
        let res = self
            .write_actor
            .enrich_checked_show(
                show_id.clone(),
                library_id,
                metadata,
                false,
                Some(self.checked_episodes(&show_id).await?),
            )
            .await
            .map_err(show_write_error)?;
        self.spawn_image_prefetch(ImagePrefetchOwner::Show(show_id));
        Ok(res)
    }

    /// Enrich one item (movie/music, or a lone episode) with the full no-waste set: extended
    /// columns, ids → `provider_ids`, trailers → `media_item_trailers`. Scan-driven movie
    /// libraries route here; music and lone episodes keep `enrich_item`.
    pub async fn enrich_item_full(
        &self,
        item_id: ItemId,
    ) -> Result<EnrichItemFullResult, EnrichmentError> {
        let item = media_item::find_with_library_by_id(&self.pool, item_id.clone()).await?;
        if let Some(season) = &item.season_id {
            return Ok(EnrichItemFullResult {
                items_written: self.enrich_linked_episode(&item, season).await?,
            });
        }
        let ticket = self.item_ticket(&item).await?;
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
                let _ = self.note_fallback_title(item_id.clone(), stem, false).await;
                return Err(EnrichmentError::UnparseableFilename(item.path.clone()));
            }
        };

        let language = self.resolved_library_language(&library_id).await;
        let metadata = {
            let this = self.clone();
            let path = item.path.clone();
            let parsed = parsed.clone();
            let fallback_title = parsed.title.clone();
            let lt = library_type;
            let language = language.clone();
            match self
                .queue
                .run(move || {
                    let this = this.clone();
                    let path = path.clone();
                    let parsed = parsed.clone();
                    let language = language.clone();
                    async move {
                        this.resolve_metadata_by_path(&path, &parsed, &lt, &language)
                            .await
                    }
                })
                .await
            {
                Ok(resolved) => resolved,
                // An ambiguous match stores nothing — write a needs-review fallback row for
                // manual resolve; other failures keep the plain missing-metadata fallback.
                Err(e) => {
                    let ambiguous = Self::is_ambiguous(&e);
                    let preserved = self
                        .note_fallback_title(item_id.clone(), fallback_title, ambiguous)
                        .await;
                    return Err(Self::failed_enrichment(e, preserved));
                }
            }
        };

        let _lease = ticket.commit().await?;
        if !self.accepts_candidate(&item_id, &metadata).await? {
            return Ok(EnrichItemFullResult::default());
        }
        let (tx, rx) = oneshot::channel();
        self.write_actor
            .send_low(WriteCommand::EnrichItemFull {
                item_id,
                library_id,
                metadata,
                library_type,
                needs_review: false,
                refresh: false,
                reply: tx,
            })
            .await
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

    /// Enrich every item in a library that lacks metadata or is flagged `needs_review`.
    /// Synchronous convenience for tests and benchmarks.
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

        let log_interval = if total <= 100 { 1 } else { 100 };

        // One batched pre-check instead of a row-at-a-time probe per item: items
        // enriched since the pre-filter are skipped. A DB error here is best-effort.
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
            if cancel.load(Ordering::Relaxed) {
                break;
            }

            // Skip items enriched between the pre-filter and now (cheap race guard).
            if let Some(existing) = by_item.get(&item.id)
                && !existing.needs_review
            {
                report.items_skipped += 1;
                continue;
            }

            let item_id = item.id.clone();
            let item_path = item.path.clone();

            // Per-item timeout from `[enrichment] per_item_timeout_seconds`.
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

            // Publish a progress event every N items for the tracing layer.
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

    /// Resolve metadata for a media item: NFO first, then network providers (a successful
    /// resolve is always a confident match).
    ///
    /// Takes a path string so it can be called from inside the rate-limiting queue closure;
    /// read-only, no database writes.
    async fn resolve_metadata_by_path(
        &self,
        path: &str,
        parsed: &ParsedFilename,
        library_type: &LibraryType,
        language: &str,
    ) -> Result<ProviderMetadata, EnrichmentError> {
        if let Some(nfo_path_clone) = sidecar(path).await? {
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
                    // NFO failed — fall back to the network path.
                }
            }
        }

        self.search_and_fetch(parsed, library_type, language).await
    }

    /// Find items in a library that need enrichment (no metadata, or metadata
    /// flagged `needs_review`), pushed down to a single LEFT JOIN.
    async fn find_enrichable_items(
        &self,
        library_id: LibraryId,
    ) -> Result<Vec<MediaItem>, EnrichmentError> {
        let items = media_item::find_enrichable_by_library_id(&self.pool, library_id).await?;
        Ok(items)
    }

    async fn search_and_fetch(
        &self,
        parsed: &ParsedFilename,
        library_type: &LibraryType,
        language: &str,
    ) -> Result<ProviderMetadata, EnrichmentError> {
        let gateway = self.gateway.snapshot();
        gateway
            .resolve_with_language(parsed, library_type, language)
            .await
            .map_err(EnrichmentError::Gateway)
    }
}
