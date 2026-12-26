//! Scan orchestration: the single-library filesystem walk, then enqueue into
//! independent enrichment/probe pools so the scan completes immediately. Publishes
//! `ScanStarted` → `ScanWalkProgress` → `ScanCompleted`; cancellation is cooperative.

use crate::LibraryId;
use crate::events::{EventBus, ScanCancelled, ScanCompleted, ScanStarted, ScanWalkProgress};
use mariner_db::models::library;
use mariner_db::models::media_item;
use mariner_db::models::tv_show;
use mariner_db::models::{LibraryType, NewLibrary};

// Re-imported for tests below.
use crate::scanner::{ScanError, ScannerService};
use crate::services::ProbeService;
use crate::services::{EnrichmentTask, EnrichmentWorkerPool};
use futures_util::FutureExt;
#[allow(unused_imports)]
use mariner_db::models::{PipelineStatus, ScanStatus};
use mariner_db::write_actor::{SqlValue, TableName, WriteActorHandle, WriteCommand};
use sqlx::SqlitePool;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use thiserror::Error;

#[derive(Error, Debug)]
#[non_exhaustive]
pub enum ScanOrchestratorError {
    #[error("a scan is already running for this library")]
    AlreadyScanning,
    /// A background pool (enrichment/probe) is still draining for this library, so
    /// the pipeline must not be re-triggered.
    #[error("a scan is already running for this library — enrichment/probing still in progress")]
    Busy,
    #[error("no scan is running for this library")]
    NotScanning,
    /// The library has no root path set (pre-1.0 row without a path).
    #[error("library path is not set — add a path before scanning")]
    PathUnset,
    #[error(transparent)]
    Model(#[from] mariner_db::models::ModelError),
    #[error(transparent)]
    Scan(#[from] ScanError),
    /// An enrichment error that must fail the pipeline; enrichment *phase* failures
    /// are normally recorded and swallowed.
    #[error(transparent)]
    Enrichment(#[from] crate::services::EnrichmentError),
    /// The library's mount circuit is open — the scan is refused before any
    /// filesystem work is spawned.
    #[error(transparent)]
    Mount(#[from] crate::services::mount_health::MountError),
}

/// Registry of in-flight scans: one cancellation flag per library. Single-process
/// server, so an in-process map suffices; entries are removed when the pipeline ends.
#[derive(Clone, Default)]
pub struct ScanRegistry {
    running: Arc<std::sync::Mutex<HashMap<LibraryId, Arc<AtomicBool>>>>,
}

impl ScanRegistry {
    pub fn is_running(&self, library_id: &LibraryId) -> bool {
        self.running
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .contains_key(library_id)
    }

    pub fn request_cancel(&self, library_id: &LibraryId) -> Result<(), ScanOrchestratorError> {
        let mut running = self.running.lock().unwrap_or_else(|p| p.into_inner());
        match running.get_mut(library_id) {
            Some(flag) => {
                flag.store(true, Ordering::Relaxed);
                Ok(())
            }
            None => Err(ScanOrchestratorError::NotScanning),
        }
    }

    /// Atomically claim the library for a start. Returns `None` when another
    /// start already owns the claim.
    fn try_claim(&self, library_id: LibraryId) -> Option<Arc<AtomicBool>> {
        let mut running = self.running.lock().unwrap_or_else(|p| p.into_inner());
        if running.contains_key(&library_id) {
            return None;
        }
        let flag = Arc::new(AtomicBool::new(false));
        running.insert(library_id, flag.clone());
        Some(flag)
    }

    fn remove(&self, library_id: &LibraryId) {
        self.running
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(library_id);
    }
}

/// Releases a start-path claim unless it is explicitly handed off to the
/// spawned pipeline, including when the caller's future is dropped mid-probe.
struct StartClaimGuard {
    registry: ScanRegistry,
    library_id: LibraryId,
    armed: bool,
}

impl StartClaimGuard {
    fn new(registry: &ScanRegistry, library_id: LibraryId) -> Self {
        Self {
            registry: registry.clone(),
            library_id,
            armed: true,
        }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for StartClaimGuard {
    fn drop(&mut self) {
        if self.armed {
            self.registry.remove(&self.library_id);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConfigImportReport {
    /// Libraries created at first boot (and scanned once).
    pub created: usize,
    /// Paths that already had a library row — skipped, not re-scanned.
    pub skipped: usize,
}

#[derive(Clone)]
pub struct ScanOrchestratorService {
    pool: SqlitePool,
    scanner: ScannerService,
    enrichment_pool: Option<EnrichmentWorkerPool>,
    probe: Option<ProbeService>,
    events: EventBus,
    registry: ScanRegistry,
    write_actor: Option<WriteActorHandle>,
    mount_health: Option<crate::services::MountHealth>,
}

impl ScanOrchestratorService {
    pub fn new(
        pool: SqlitePool,
        scanner: ScannerService,
        events: EventBus,
        write_actor: Option<WriteActorHandle>,
    ) -> Self {
        Self {
            pool,
            scanner,
            enrichment_pool: None,
            probe: None,
            events,
            registry: ScanRegistry::default(),
            write_actor,
            mount_health: None,
        }
    }

    /// Attach the mount-health registry: a trigger probes the root once (bounded) and
    /// refuses to start when the circuit is open; the pipeline re-checks the cached verdict.
    pub fn with_mount_health(mut self, mount_health: crate::services::MountHealth) -> Self {
        self.mount_health = Some(mount_health);
        self
    }

    pub fn with_enrichment_pool(mut self, pool: EnrichmentWorkerPool) -> Self {
        self.enrichment_pool = Some(pool);
        self
    }

    /// Attach the probe service (ffprobe jobs go through the shared queue).
    pub fn with_probe(mut self, probe: ProbeService) -> Self {
        self.probe = Some(probe);
        self
    }

    /// Attach a WriteActor handle to this orchestrator and its inner scanner.
    pub fn with_write_actor(mut self, handle: WriteActorHandle) -> Self {
        self.write_actor = Some(handle.clone());
        self.scanner = self.scanner.with_write_actor(handle);
        self
    }

    pub fn is_scanning(&self, library_id: &LibraryId) -> bool {
        self.registry.is_running(library_id)
    }

    /// Start a scan pipeline in the background. Validates synchronously so the route
    /// can return 404 (unknown), 422 (path unset) or 409 (already running) first.
    pub async fn start(&self, library_id: LibraryId) -> Result<(), ScanOrchestratorError> {
        let library = library::find_by_id(&self.pool, library_id.clone()).await?;
        if library.path.is_empty() {
            return Err(ScanOrchestratorError::PathUnset);
        }

        // Claim before the first side effect or await: concurrent triggers must
        // observe the claim instead of both probing and spawning a pipeline.
        let cancel = self
            .registry
            .try_claim(library_id.clone())
            .ok_or(ScanOrchestratorError::AlreadyScanning)?;
        let mut claim = StartClaimGuard::new(&self.registry, library_id.clone());

        // Background pools still active → refuse: the walk registry covers only the walk,
        // which finishes in ms, so without this gate a re-scan would re-enqueue mid-run.
        if self
            .enrichment_pool
            .as_ref()
            .is_some_and(|p| p.active(&library_id))
            || self.probe.as_ref().is_some_and(|p| p.active(&library_id))
        {
            return Err(ScanOrchestratorError::Busy);
        }

        // Probe the mount while the claim is held: a dead mount fails the
        // trigger cleanly (503), and the guard releases the claim for a retry.
        if let Some(mount_health) = &self.mount_health {
            mount_health.probe_now(&library_id).await?;
        }

        // The spawned pipeline owns cleanup from here.
        claim.disarm();
        let this = self.clone();
        let cleanup_id = library_id.clone();
        let cancel_check = cancel.clone();
        tokio::spawn(async move {
            // catch_unwind: a panic in run_pipeline must still clean up the registry entry,
            // or the library stays "scanning" until the next restart.
            let outcome = std::panic::AssertUnwindSafe(this.run_pipeline(library_id, cancel))
                .catch_unwind()
                .await;
            // A cancel that raced the pipeline's final pool check must still stop
            // work the pipeline just enqueued.
            if cancel_check.load(Ordering::Relaxed) {
                if let Some(pool) = &this.enrichment_pool
                    && pool.active(&cleanup_id)
                {
                    pool.cancel_run(&cleanup_id);
                }
                if let Some(probe) = &this.probe
                    && probe.active(&cleanup_id)
                {
                    probe.cancel_run(&cleanup_id).await;
                }
            }
            this.registry.remove(&cleanup_id);
            match outcome {
                Ok(Ok(())) => {}
                Ok(Err(e)) => {
                    tracing::error!(library_id = %cleanup_id, error = %e, "scan pipeline failed");
                }
                Err(panic) => {
                    let msg = panic
                        .downcast_ref::<&str>()
                        .map(|s| s.to_string())
                        .or_else(|| panic.downcast_ref::<String>().cloned())
                        .unwrap_or_else(|| "unknown panic".to_owned());
                    tracing::error!(
                        library_id = %cleanup_id,
                        panic = %msg,
                        "scan pipeline panicked — library scan_status reset to idle"
                    );
                    if let Some(ref wa) = this.write_actor {
                        let (tx, rx) = tokio::sync::oneshot::channel();
                        let _ = wa
                            .send_low(WriteCommand::GenericUpdate {
                                table: TableName::Libraries,
                                set_columns: vec!["scan_status"],
                                set_values: vec![SqlValue::text("idle")],
                                filter_columns: vec!["id"],
                                filter_values: vec![SqlValue::text(cleanup_id.as_str())],
                                reply: tx,
                            })
                            .await;
                        if let Ok(Err(e)) = rx.await {
                            tracing::error!(library_id = %cleanup_id, error = %e, "failed to reset scan_status after panic");
                        }
                    }
                }
            }
        });
        Ok(())
    }

    /// Request cancellation: stops an in-flight walk and scan-fed enqueueing, and
    /// cancels queued-not-started enrichment/probe work created by the scan run.
    /// Accepted while the scan pipeline or its scan-fed pools are still active.
    pub async fn cancel(&self, library_id: &LibraryId) -> Result<(), ScanOrchestratorError> {
        let pipeline_cancelled = self.registry.request_cancel(library_id).is_ok();
        let enrichment_active = self
            .enrichment_pool
            .as_ref()
            .is_some_and(|p| p.active(library_id));
        let probe_active = self.probe.as_ref().is_some_and(|p| p.active(library_id));
        if !pipeline_cancelled && !enrichment_active && !probe_active {
            return Err(ScanOrchestratorError::NotScanning);
        }
        if !pipeline_cancelled {
            if enrichment_active && let Some(pool) = &self.enrichment_pool {
                pool.cancel_run(library_id);
            }
            if probe_active && let Some(probe) = &self.probe {
                probe.cancel_run(library_id).await;
            }
        }
        self.events
            .publish(&ScanCancelled {
                library_id: library_id.clone(),
            })
            .await;
        Ok(())
    }

    /// Set `scan_status` on a library via the WriteActor; fire-and-forget, errors are logged.
    async fn write_scan_status(&self, library_id: &LibraryId, status: &str) {
        let wa = match &self.write_actor {
            Some(wa) => wa,
            None => {
                tracing::warn!(library_id = %library_id, "no WriteActor — scan_status write skipped");
                return;
            }
        };
        let (tx, rx) = tokio::sync::oneshot::channel();
        if wa
            .send_low(WriteCommand::GenericUpdate {
                table: TableName::Libraries,
                set_columns: vec!["scan_status"],
                set_values: vec![SqlValue::text(status)],
                filter_columns: vec!["id"],
                filter_values: vec![SqlValue::text(library_id.as_str())],
                reply: tx,
            })
            .await
            .is_err()
        {
            tracing::error!(library_id = %library_id, "write_actor not running — scan_status not updated");
            return;
        }
        if let Ok(Err(e)) = rx.await {
            tracing::error!(library_id = %library_id, status = %status, error = %e, "scan_status update failed");
        }
    }

    async fn write_scan_completed(&self, library_id: &LibraryId, now: i64) {
        let wa = match &self.write_actor {
            Some(wa) => wa,
            None => {
                tracing::warn!(library_id = %library_id, "no WriteActor — scan_completed write skipped");
                return;
            }
        };
        let (tx, rx) = tokio::sync::oneshot::channel();
        if wa
            .send_low(WriteCommand::GenericUpdate {
                table: TableName::Libraries,
                set_columns: vec!["last_scan_at", "scan_status", "updated_at"],
                set_values: vec![
                    SqlValue::integer(now),
                    SqlValue::text("idle"),
                    SqlValue::integer(now),
                ],
                filter_columns: vec!["id"],
                filter_values: vec![SqlValue::text(library_id.as_str())],
                reply: tx,
            })
            .await
            .is_err()
        {
            tracing::error!(library_id = %library_id, "write_actor not running — scan_completed not recorded");
            return;
        }
        if let Ok(Err(e)) = rx.await {
            tracing::error!(library_id = %library_id, error = %e, "record_scan_completed failed");
        }
    }

    /// Persist a pool's status columns and enqueue-snapshot counters; fire-and-forget
    /// like [`write_scan_status`](Self::write_scan_status).
    async fn write_pipeline_status(
        &self,
        library_id: &LibraryId,
        pool: &str,
        status: &str,
        done: i64,
        total: i64,
        failed: i64,
    ) {
        let wa = match &self.write_actor {
            Some(wa) => wa,
            None => {
                tracing::warn!(
                    library_id = %library_id,
                    "no WriteActor — pipeline status write skipped"
                );
                return;
            }
        };
        let (set_columns, set_values): (Vec<&'static str>, Vec<SqlValue>) = match pool {
            "enrichment" => (
                vec![
                    "enrichment_status",
                    "enrichment_done",
                    "enrichment_total",
                    "enrichment_failed",
                ],
                vec![
                    SqlValue::text(status),
                    SqlValue::integer(done),
                    SqlValue::integer(total),
                    SqlValue::integer(failed),
                ],
            ),
            "probe" => (
                vec!["probe_status", "probe_done", "probe_total", "probe_failed"],
                vec![
                    SqlValue::text(status),
                    SqlValue::integer(done),
                    SqlValue::integer(total),
                    SqlValue::integer(failed),
                ],
            ),
            other => {
                tracing::error!(pool = other, "write_pipeline_status: unknown pool");
                return;
            }
        };
        let (tx, rx) = tokio::sync::oneshot::channel();
        if wa
            .send_low(WriteCommand::GenericUpdate {
                table: TableName::Libraries,
                set_columns,
                set_values,
                filter_columns: vec!["id"],
                filter_values: vec![SqlValue::text(library_id.as_str())],
                reply: tx,
            })
            .await
            .is_err()
        {
            tracing::error!(
                library_id = %library_id,
                "write_actor not running — pipeline status not updated"
            );
            return;
        }
        if let Ok(Err(e)) = rx.await {
            tracing::error!(
                library_id = %library_id,
                pool = %pool,
                status = %status,
                error = %e,
                "pipeline status update failed"
            );
        }
    }

    /// Run the full pipeline synchronously (also used by [`start`](Self::start)): publishes
    /// the scan events and persists `scan_status`/`last_scan_at`. An enrichment-phase
    /// failure is logged and swallowed; a walk failure resets the status and propagates.
    pub async fn run_pipeline(
        &self,
        library_id: LibraryId,
        cancel: Arc<AtomicBool>,
    ) -> Result<(), ScanOrchestratorError> {
        let started = crate::util::now_secs()?;
        let library = library::find_by_id(&self.pool, library_id.clone()).await?;
        if library.path.is_empty() {
            return Err(ScanOrchestratorError::PathUnset);
        }

        // Cache-only re-check: `start` probed synchronously, but direct callers still need the verdict.
        if let Some(mount_health) = &self.mount_health {
            mount_health.ensure_available(&library_id)?;
        }

        self.write_scan_status(&library_id, "scanning").await;
        self.events
            .publish(&ScanStarted {
                library_id: library_id.clone(),
            })
            .await;

        // Forward progress from the sync scanner callback to the async bus over a bounded
        // channel: a stalled bus drops samples rather than growing the queue.
        let (tx, mut rx) = tokio::sync::mpsc::channel::<ScanWalkProgress>(1024);
        let events = self.events.clone();
        let forwarder = tokio::spawn(async move {
            while let Some(progress) = rx.recv().await {
                events.publish(&progress).await;
            }
        });

        let root = PathBuf::from(&library.path);
        let progress_tx = tx.clone();
        let scan_result = self
            .scanner
            .scan_library_with_progress_cancellable(
                &library,
                &root,
                cancel.as_ref(),
                move |progress| {
                    // Dropping a sample when the bus is stalled is correct — the next one supersedes it.
                    let _ = progress_tx.try_send(progress);
                },
            )
            .await;

        drop(tx);
        let _ = forwarder.await;

        let scan = match scan_result {
            Ok(report) => report,
            Err(ScanError::Cancelled) => {
                self.write_scan_status(&library_id, "idle").await;
                return Ok(());
            }
            Err(e) => {
                self.write_scan_status(&library_id, "idle").await;
                return Err(e.into());
            }
        };

        // Post-walk: each pool is stamped 'running' with its enqueue-snapshot counters
        // BEFORE tasks are enqueued (both writes go through the serial WriteActor, so the
        // stamp lands first); a 0-work pool leaves the previous run's summary untouched.
        // Trickplay is deliberately not enqueued here: the scan never feeds sprite generation.
        // The scan result already committed; a cancel arriving now skips/cancels pools
        // but never discards this completed record.
        if !cancel.load(Ordering::Relaxed) {
            // Enrichment: after a completed run only items/shows new or changed this scan
            // are enqueued, so permanent failures are not replayed; a never-completed
            // status (idle, or a crash reset) takes the full catch-up pass.
            if let Some(ref pool) = self.enrichment_pool {
                // TV enriches SHOW-first: one show-enrichment task per show covers its whole
                // season→episode tree, so linked episodes get no per-item task. Files that never
                // parsed into a show (no `season_id`) have no show to ride on and keep one.
                let item_tasks: Vec<EnrichmentTask> = {
                    let find = if library.enrichment_status == PipelineStatus::Done {
                        media_item::find_enrichable_by_library_id_since(
                            &self.pool,
                            library_id.clone(),
                            started,
                        )
                        .await?
                    } else {
                        media_item::find_enrichable_by_library_id(&self.pool, library_id.clone())
                            .await?
                    };
                    find.into_iter()
                        // TV: only unparsed files (no `season_id`) — linked episodes ride their Show task.
                        .filter(|item| {
                            library.r#type != LibraryType::Tv || item.season_id.is_none()
                        })
                        .map(|item| EnrichmentTask::Item {
                            item_id: item.id,
                            library_id: library_id.clone(),
                            path: item.path,
                            mtime: item.mtime,
                            generation: 0,
                        })
                        .collect()
                };

                // Shows needing enrichment (missing poster, or seasons with a NULL name).
                let mut show_tasks: Vec<EnrichmentTask> = Vec::new();
                if library.r#type == LibraryType::Tv {
                    let shows = if library.enrichment_status == PipelineStatus::Done {
                        tv_show::find_shows_needing_enrichment_since(
                            &self.pool,
                            library_id.clone(),
                            started,
                        )
                        .await?
                    } else {
                        tv_show::find_shows_needing_enrichment(&self.pool, library_id.clone())
                            .await?
                    };
                    show_tasks = shows
                        .into_iter()
                        .map(|show| EnrichmentTask::Show {
                            show_id: show.id,
                            library_id: library_id.clone(),
                        })
                        .collect();
                }

                let item_count = item_tasks.len();
                let show_count = show_tasks.len();
                if item_count + show_count > 0
                    && pool.has_workers()
                    && !cancel.load(Ordering::Relaxed)
                {
                    pool.note_run_started(&library_id);
                    // Write BEFORE enqueue: both go through the serial WriteActor, so the
                    // 'running' stamp lands before any worker completion write. `enrichment_total`
                    // is the ITEM count; shows gate completion via in-memory `pending_shows`.
                    self.write_pipeline_status(
                        &library_id,
                        "enrichment",
                        "running",
                        0,
                        item_count as i64,
                        0,
                    )
                    .await;
                    if cancel.load(Ordering::Relaxed) {
                        pool.cancel_run(&library_id);
                    }
                    let _ = pool.enqueue(item_tasks).await;
                    let _ = pool.enqueue(show_tasks).await;
                    if cancel.load(Ordering::Relaxed) {
                        pool.cancel_run(&library_id);
                    }
                    tracing::info!(
                        %library_id,
                        items = item_count,
                        shows = show_count,
                        "scan: {} items + {} shows enqueued for enrichment",
                        item_count,
                        show_count
                    );
                }
            }

            // Probe candidates: no technical row or a changed mtime; the verdict
            // row trims terminal failures, so an unchanged re-scan enqueues 0.
            // One bulk scan job visits the durable pending set in pages, so a
            // library larger than the queue cap never drops probe candidates.
            if !cancel.load(Ordering::Relaxed)
                && let Some(ref probe) = self.probe
            {
                let snapshot_at = crate::util::now_secs()?;
                let count = probe
                    .scan_candidate_count_at(&library_id, snapshot_at)
                    .await?;
                if count > 0 && probe.has_workers() && !cancel.load(Ordering::Relaxed) {
                    let run = probe.note_run_started(&library_id);
                    self.write_pipeline_status(&library_id, "probe", "running", 0, count as i64, 0)
                        .await;
                    let mut accepted = 0usize;
                    if cancel.load(Ordering::Relaxed) {
                        probe.cancel_run(&library_id).await;
                    } else {
                        accepted = probe
                            .enqueue_scan_run(&library_id, count, snapshot_at)
                            .await;
                        if cancel.load(Ordering::Relaxed) {
                            probe.cancel_run(&library_id).await;
                        }
                    }
                    // Close the enqueue phase even when zero jobs were accepted:
                    // the run guard seals on drop too, so an unwind cannot leave it open.
                    run.seal().await;

                    tracing::info!(
                        %library_id,
                        items = accepted as u64,
                        candidates = count as u64,
                        enrichment = self.enrichment_pool.is_some(),
                        probe = true,
                        "scan: {} candidates accepted into the background worker pool",
                        accepted
                    );
                }
            }
        }

        // The scan itself committed; cancel only stops/cancels the scan-fed pools.
        let finished = crate::util::now_secs()?;
        self.write_scan_completed(&library_id, finished).await;

        self.events
            .publish(&ScanCompleted {
                library_id,
                scan,
                duration_secs: finished.saturating_sub(started) as u64,
            })
            .await;

        Ok(())
    }

    /// Register config-declared root paths as libraries at first boot (scanning each new
    /// one once); paths that already have a row are skipped.
    pub async fn import_config_paths(
        &self,
        paths: &[std::path::PathBuf],
    ) -> Result<ConfigImportReport, ScanOrchestratorError> {
        let mut report = ConfigImportReport {
            created: 0,
            skipped: 0,
        };

        for path in paths {
            // Trim the trailing slash so `/media/movies` and `/media/movies/` match the same
            // row instead of duplicating the library (and colliding on the unique name).
            let path_str = path.to_string_lossy().trim_end_matches('/').to_owned();
            if path_str.is_empty() {
                tracing::warn!(
                    raw = %path.to_string_lossy(),
                    "skipping configured library path — empty or root"
                );
                continue;
            }
            match library::find_by_path(&self.pool, &path_str).await? {
                Some(_) => report.skipped += 1,
                None => {
                    let name = path
                        .file_name()
                        .map(|n| n.to_string_lossy().to_string())
                        .filter(|n| !n.is_empty())
                        .unwrap_or_else(|| "Media".to_owned());
                    // Type guessed from the folder name; "other" libraries scan nothing, so warn below.
                    let r#type = crate::services::library::guess_library_type(&name);
                    let now = crate::util::now_secs()?;
                    let new_lib = NewLibrary {
                        name,
                        r#type,
                        path: path_str,
                        trickplay_enabled: true,
                        language: None,
                        created_at: now,
                        updated_at: now,
                    };
                    let wa = match &self.write_actor {
                        Some(wa) => wa,
                        None => {
                            return Err(mariner_db::models::ModelError::DatabaseError(
                                "write_actor required to create library".to_owned(),
                            )
                            .into());
                        }
                    };
                    let lib = match library::insert(wa, &new_lib).await {
                        Ok(lib) => lib,
                        Err(mariner_db::models::ModelError::DuplicateLibrary(_)) => {
                            tracing::warn!(
                                path = %new_lib.path,
                                "skipping configured library path — a library with this name already exists"
                            );
                            continue;
                        }
                        Err(e) => return Err(e.into()),
                    };
                    report.created += 1;
                    if r#type == mariner_db::models::LibraryType::Other {
                        tracing::warn!(
                            path = %lib.path,
                            "configured library type guessed as 'other' — set its type in the UI so it can be scanned"
                        );
                    }
                    let lib_id = lib.id.clone();
                    let lib_path = lib.path.clone();
                    if let Err(e) = self.start(lib.id).await {
                        tracing::warn!(
                            library_id = %lib_id,
                            path = %lib_path,
                            error = %e,
                            "configured library scan start failed — library was created but must be scanned manually"
                        );
                    }
                }
            }
        }

        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::{DomainEvent, EventSubscriber};
    use crate::services::LibraryService;
    use crate::test_support;
    use async_trait::async_trait;
    use mariner_db::models::media_item;
    use mariner_db::models::{Library, LibraryType};
    use std::fs;
    use std::sync::Mutex;
    use std::sync::atomic::AtomicUsize;
    use tempfile::TempDir;

    struct GatedMountProbe {
        started: Arc<tokio::sync::Semaphore>,
        gate: Arc<tokio::sync::Semaphore>,
        calls: Arc<AtomicUsize>,
    }

    #[async_trait]
    impl crate::services::mount_health::MountProbe for GatedMountProbe {
        async fn probe(
            &self,
            _library_id: &LibraryId,
        ) -> Result<(), crate::services::mount_health::MountProbeError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            self.started.add_permits(1);
            let _permit = self.gate.acquire().await.map_err(|_| {
                crate::services::mount_health::MountProbeError::Failed("gate closed".to_owned())
            })?;
            Ok(())
        }
    }

    /// Test subscriber that records the names of every event it sees.
    #[derive(Clone)]
    struct CapturingSubscriber {
        seen: Arc<Mutex<Vec<&'static str>>>,
    }

    #[async_trait]
    impl EventSubscriber for CapturingSubscriber {
        fn interested_in(&self, _event: &dyn DomainEvent) -> bool {
            true
        }

        async fn handle(&self, event: &dyn DomainEvent) {
            self.seen.lock().unwrap().push(event.event_name());
        }
    }

    /// Create a library backed by a temp dir containing one matching file.
    async fn library_with_file(pool: &SqlitePool, handle: WriteActorHandle) -> (Library, TempDir) {
        let dir = TempDir::new().expect("temp dir");
        fs::write(dir.path().join("movie.mkv"), b"content").expect("write file");
        let created = LibraryService::new(pool.clone())
            .with_write_actor(handle)
            .create(
                "Movies".into(),
                LibraryType::Movie,
                dir.path().to_string_lossy().into_owned(),
            )
            .await
            .expect("create library");
        (created.library, dir)
    }

    async fn orchestrator(
        pool: &SqlitePool,
        write_actor: WriteActorHandle,
        bus: EventBus,
    ) -> ScanOrchestratorService {
        ScanOrchestratorService::new(
            pool.clone(),
            ScannerService::with_event_bus(pool.clone(), bus.clone())
                .with_write_actor(write_actor.clone()),
            bus,
            Some(write_actor),
        )
    }

    #[tokio::test]
    async fn pipeline_inserts_items_and_publishes_events() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let (lib, _media_dir) = library_with_file(&pool, handle.clone()).await;

        let mut bus = EventBus::new();
        let seen = Arc::new(Mutex::new(Vec::new()));
        bus.subscribe(CapturingSubscriber { seen: seen.clone() });
        let orchestrator = orchestrator(&pool, handle, bus).await;

        orchestrator
            .run_pipeline(lib.id.clone(), Arc::new(AtomicBool::new(false)))
            .await
            .expect("pipeline should succeed");

        let items = media_item::find_scan_preload_by_library_id(&pool, lib.id.clone())
            .await
            .expect("preload");
        assert_eq!(items.len(), 1);

        let stored = library::find_by_id(&pool, lib.id).await.expect("find");
        assert_eq!(stored.scan_status, ScanStatus::Idle);
        assert!(stored.last_scan_at.is_some(), "last_scan_at should be set");

        let events = seen.lock().unwrap();
        assert!(events.contains(&"scan.started"), "events: {events:?}");
        assert!(events.contains(&"library.scanned"), "events: {events:?}");
        assert!(events.contains(&"scan.completed"), "events: {events:?}");
    }

    #[tokio::test]
    async fn pipeline_fires_walk_progress_for_many_files() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let dir = TempDir::new().expect("temp dir");
        // 205 matching files → progress fires at 100 and 200.
        for i in 0..205 {
            fs::write(dir.path().join(format!("movie_{i:04}.mkv")), b"x").expect("write");
        }
        let created = LibraryService::new(pool.clone())
            .with_write_actor(handle.clone())
            .create(
                "Movies".into(),
                LibraryType::Movie,
                dir.path().to_string_lossy().into_owned(),
            )
            .await
            .expect("create library");

        let mut bus = EventBus::new();
        let seen = Arc::new(Mutex::new(Vec::new()));
        bus.subscribe(CapturingSubscriber { seen: seen.clone() });
        let orchestrator = orchestrator(&pool, handle.clone(), bus).await;

        orchestrator
            .run_pipeline(created.library.id.clone(), Arc::new(AtomicBool::new(false)))
            .await
            .expect("pipeline");

        let progress_count = seen
            .lock()
            .unwrap()
            .iter()
            .filter(|name| **name == "scan.walk_progress")
            .count();
        assert_eq!(progress_count, 2, "throttled to every 100 files");
    }

    #[tokio::test]
    async fn start_rejects_already_running_scan() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let (lib, _media_dir) = library_with_file(&pool, handle.clone()).await;
        let orchestrator = orchestrator(&pool, handle, EventBus::new()).await;

        // Simulate an in-flight scan deterministically (a real one could finish first).
        assert!(orchestrator.registry.try_claim(lib.id.clone()).is_some());

        let err = orchestrator
            .start(lib.id.clone())
            .await
            .expect_err("second start");
        assert!(matches!(err, ScanOrchestratorError::AlreadyScanning));
        assert!(orchestrator.is_scanning(&lib.id));
    }

    #[tokio::test]
    async fn start_rejects_missing_library_and_unset_path() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let orchestrator = orchestrator(&pool, handle, EventBus::new()).await;

        let err = orchestrator
            .start(LibraryId::new())
            .await
            .expect_err("missing");
        assert!(matches!(
            err,
            ScanOrchestratorError::Model(mariner_db::models::ModelError::LibraryNotFound(_))
        ));

        // A row without a path (pre-1.0 backfill) cannot be scanned yet.
        let lib = test_support::seed_library(&db.handle, "No Path", LibraryType::Movie, "").await;
        let err = orchestrator.start(lib.id).await.expect_err("no path");
        assert!(matches!(err, ScanOrchestratorError::PathUnset));
    }

    /// A gated mount probe keeps the first start in flight while a concurrent
    /// trigger races it; only the claimant may probe and spawn a pipeline.
    #[tokio::test]
    async fn concurrent_start_is_rejected_while_the_claim_is_held() {
        use crate::services::mount_health::{MountHealth, MountHealthConfig};

        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let (lib, media_dir) = library_with_file(&pool, handle.clone()).await;

        let started = Arc::new(tokio::sync::Semaphore::new(0));
        let gate = Arc::new(tokio::sync::Semaphore::new(0));
        let calls = Arc::new(AtomicUsize::new(0));
        let health = MountHealth::with_probe(
            MountHealthConfig::default(),
            Arc::new(GatedMountProbe {
                started: started.clone(),
                gate: gate.clone(),
                calls: calls.clone(),
            }),
        );
        let orchestrator = orchestrator(&pool, handle, EventBus::new())
            .await
            .with_mount_health(health);

        let first = {
            let orchestrator = orchestrator.clone();
            let library_id = lib.id.clone();
            tokio::spawn(async move { orchestrator.start(library_id).await })
        };

        let permit = tokio::time::timeout(std::time::Duration::from_secs(1), started.acquire())
            .await
            .expect("first start should reach the mount probe")
            .expect("probe gate should stay open for waiters");
        drop(permit);

        let err = orchestrator
            .start(lib.id.clone())
            .await
            .expect_err("concurrent start must lose the claim");
        assert!(matches!(err, ScanOrchestratorError::AlreadyScanning));
        assert_eq!(
            calls.load(Ordering::SeqCst),
            1,
            "the losing trigger must not probe the mount"
        );
        assert!(orchestrator.is_scanning(&lib.id));

        gate.add_permits(1);
        first
            .await
            .expect("first start task joined")
            .expect("first start succeeds");

        // Let the spawned pipeline release the claim before the temp dir drops.
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        while orchestrator.is_scanning(&lib.id) {
            assert!(
                tokio::time::Instant::now() < deadline,
                "pipeline did not release the claim"
            );
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        drop(media_dir);
    }

    #[tokio::test]
    async fn dropped_start_future_mid_probe_releases_the_start_claim() {
        use crate::services::mount_health::{MountHealth, MountHealthConfig};

        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let (lib, _media_dir) = library_with_file(&pool, handle.clone()).await;

        let started = Arc::new(tokio::sync::Semaphore::new(0));
        let gate = Arc::new(tokio::sync::Semaphore::new(0));
        let calls = Arc::new(AtomicUsize::new(0));
        let health = MountHealth::with_probe(
            MountHealthConfig::default(),
            Arc::new(GatedMountProbe {
                started: started.clone(),
                gate: gate.clone(),
                calls: calls.clone(),
            }),
        );
        let orchestrator = orchestrator(&pool, handle, EventBus::new())
            .await
            .with_mount_health(health);

        let start_task = {
            let orchestrator = orchestrator.clone();
            let library_id = lib.id.clone();
            tokio::spawn(async move { orchestrator.start(library_id).await })
        };

        let permit = tokio::time::timeout(std::time::Duration::from_secs(1), started.acquire())
            .await
            .expect("start should reach the mount probe")
            .expect("probe gate should stay open for waiters");
        drop(permit);
        assert!(
            orchestrator.is_scanning(&lib.id),
            "the claim is held while the probe is pending"
        );

        start_task.abort();
        let err = start_task
            .await
            .expect_err("aborting the start task must cancel its future");
        assert!(err.is_cancelled());
        assert!(
            !orchestrator.is_scanning(&lib.id),
            "dropping the start future must release the claim"
        );
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        // Let the spawned probe task finish after the outer future is gone.
        gate.add_permits(1);
    }

    #[tokio::test]
    async fn failed_mount_probe_releases_the_start_claim() {
        use crate::services::mount_health::{
            MountHealth, MountHealthConfig, MountProbe, MountProbeError,
        };

        struct FailingProbe;

        #[async_trait]
        impl MountProbe for FailingProbe {
            async fn probe(&self, _library_id: &LibraryId) -> Result<(), MountProbeError> {
                Err(MountProbeError::Failed(
                    "simulated offline mount".to_owned(),
                ))
            }
        }

        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let (lib, _media_dir) = library_with_file(&pool, handle.clone()).await;
        let health = MountHealth::with_probe(MountHealthConfig::default(), Arc::new(FailingProbe));
        let orchestrator = orchestrator(&pool, handle, EventBus::new())
            .await
            .with_mount_health(health);

        let err = orchestrator
            .start(lib.id.clone())
            .await
            .expect_err("offline mount must fail the start");
        assert!(matches!(err, ScanOrchestratorError::Mount(_)));
        assert!(
            !orchestrator.is_scanning(&lib.id),
            "failed probe must release the claim for a later retry"
        );
    }

    #[tokio::test]
    async fn cancel_requires_a_running_scan() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let (lib, _media_dir) = library_with_file(&pool, handle.clone()).await;
        let orchestrator = orchestrator(&pool, handle, EventBus::new()).await;

        let err = orchestrator
            .cancel(&lib.id)
            .await
            .expect_err("nothing running");
        assert!(matches!(err, ScanOrchestratorError::NotScanning));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn import_config_paths_creates_and_scans_once() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let dir = TempDir::new().expect("temp dir");
        // The type heuristic reads the folder name, so use a hinting subfolder.
        let movies = dir.path().join("Movies");
        fs::create_dir(&movies).expect("create Movies");
        fs::write(movies.join("movie.mkv"), b"x").expect("write");
        let orchestrator = orchestrator(&pool, handle, EventBus::new()).await;

        let first = orchestrator
            .import_config_paths(&[movies])
            .await
            .expect("first import");
        assert_eq!(first.created, 1);
        assert_eq!(first.skipped, 0);

        // Wait for the background scan to insert the file.
        let mut items = Vec::new();
        for _ in 0..50 {
            let libs = library::find_all(&pool).await.expect("find_all");
            if let Some(lib) = libs.first() {
                items = media_item::find_scan_preload_by_library_id(&pool, lib.id.clone())
                    .await
                    .expect("preload");
                if !items.is_empty() {
                    break;
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        assert_eq!(items.len(), 1, "configured library should be scanned once");

        // Second boot: row exists → skipped, no duplicate.
        let second = orchestrator
            .import_config_paths(&[dir.path().join("Movies")])
            .await
            .expect("second import");
        assert_eq!(second.created, 0);
        assert_eq!(second.skipped, 1);
        assert_eq!(library::count(&pool).await.expect("count"), 1);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn import_config_paths_normalizes_trailing_slashes() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let dir = TempDir::new().expect("temp dir");
        let movies = dir.path().join("Movies");
        fs::create_dir(&movies).expect("create Movies");
        let orchestrator = orchestrator(&pool, handle, EventBus::new()).await;

        // First boot with a trailing slash — must create the row (and scan it).
        let mut with_slash = movies.as_os_str().to_os_string();
        with_slash.push("/");
        let first = orchestrator
            .import_config_paths(&[PathBuf::from(with_slash)])
            .await
            .expect("first import");
        assert_eq!(first.created, 1);
        assert_eq!(first.skipped, 0);

        // Second boot without the slash: the normalized path matches, so it is skipped.
        let second = orchestrator
            .import_config_paths(std::slice::from_ref(&movies))
            .await
            .expect("second import");
        assert_eq!(second.created, 0);
        assert_eq!(second.skipped, 1);
        assert_eq!(library::count(&pool).await.expect("count"), 1);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn import_config_paths_name_collision_skips_and_continues() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let dir = TempDir::new().expect("temp dir");
        let movies_a = dir.path().join("Movies");
        let movies_b = dir.path().join("nested").join("Movies");
        fs::create_dir_all(&movies_b).expect("create nested Movies");
        let orchestrator = orchestrator(&pool, handle, EventBus::new()).await;

        let first = orchestrator
            .import_config_paths(std::slice::from_ref(&movies_a))
            .await
            .expect("first import");
        assert_eq!(first.created, 1);

        // Same basename must be skipped with a warning, not abort the import.
        let second = orchestrator
            .import_config_paths(&[movies_b])
            .await
            .expect("second import must not abort");
        assert_eq!(second.created, 0);
        assert_eq!(second.skipped, 0);
        assert_eq!(library::count(&pool).await.expect("count"), 1);
    }

    /// Full production path: walk → enqueue → workers enrich asynchronously.
    #[tokio::test]
    async fn pipeline_with_enrichment_pool_enqueues_and_enriches() {
        use crate::services::EnrichmentService;
        use mariner_db::models::media_metadata;
        use mariner_providers::gateway::Gateway;
        use mariner_providers::{
            MatchProvider, ProviderError, ProviderMediaType, ProviderMetadata, ProviderSearchResult,
        };

        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let (lib, _dir) = library_with_file(&pool, handle.clone()).await;

        struct QuickProvider;
        #[async_trait]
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
                    poster_url: None,
                }])
            }
            async fn fetch_details(
                &self,
                _provider_id: &str,
            ) -> Result<ProviderMetadata, ProviderError> {
                Ok(ProviderMetadata {
                    provider_id: "quick-1".into(),
                    title: "Quick Movie".into(),
                    year: Some(2020),
                    media_type: ProviderMediaType::Movie,
                    runtime: None,
                    overview: None,
                    poster_url: None,
                    provider: "quick".into(),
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

        let gateway =
            Gateway::new().with_match_providers(LibraryType::Movie, vec![Arc::new(QuickProvider)]);
        let service =
            EnrichmentService::new_for_test(pool.clone(), gateway, EventBus::new(), handle.clone())
                .await;
        let enrichment_pool = service.spawn_pool();

        let bus = EventBus::new();
        let orchestrator = ScanOrchestratorService::new(
            pool.clone(),
            ScannerService::with_event_bus(pool.clone(), bus.clone())
                .with_write_actor(handle.clone()),
            bus,
            Some(handle),
        )
        .with_enrichment_pool(enrichment_pool);

        orchestrator
            .run_pipeline(lib.id.clone(), Arc::new(AtomicBool::new(false)))
            .await
            .expect("pipeline should succeed");

        let items = media_item::find_by_library_id(&pool, lib.id.clone())
            .await
            .expect("query");
        assert_eq!(items.len(), 1, "walk should find the file");

        // Poll — workers are async.
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            let meta = media_metadata::find_optional_by_media_item_id(&pool, items[0].id.clone())
                .await
                .expect("query");
            if meta.is_some() {
                break;
            }
            if tokio::time::Instant::now() > deadline {
                panic!("enrichment pool did not process item within 5s");
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }

        let stored = library::find_by_id(&pool, lib.id).await.expect("find");
        assert_eq!(stored.scan_status, ScanStatus::Idle);
        assert!(stored.last_scan_at.is_some());
    }

    /// The post-walk enqueue writes 'running' + the item total before enqueuing, and the
    /// pool finalizes 'done' with the final counters once workers drain.
    #[tokio::test]
    async fn pipeline_stamps_running_then_done_with_final_counters() {
        use crate::services::EnrichmentService;
        use mariner_providers::gateway::Gateway;
        use mariner_providers::{
            MatchProvider, ProviderError, ProviderMediaType, ProviderMetadata, ProviderSearchResult,
        };
        use std::time::Duration;

        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let (lib, _dir) = library_with_file(&pool, handle.clone()).await;

        // Blocks in `search` so the single task stays in flight and 'running' is observable.
        let gate = Arc::new(tokio::sync::Semaphore::new(0));
        struct GatedProvider {
            gate: Arc<tokio::sync::Semaphore>,
        }
        #[async_trait]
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
                    title: "Gated Movie".into(),
                    year: Some(2020),
                    media_type: ProviderMediaType::Movie,
                    poster_url: None,
                }])
            }
            async fn fetch_details(
                &self,
                _provider_id: &str,
            ) -> Result<ProviderMetadata, ProviderError> {
                Ok(ProviderMetadata {
                    provider_id: "gated-1".into(),
                    title: "Gated Movie".into(),
                    year: Some(2020),
                    media_type: ProviderMediaType::Movie,
                    runtime: None,
                    overview: None,
                    poster_url: None,
                    provider: "gated".into(),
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

        let gateway = Gateway::new().with_match_providers(
            LibraryType::Movie,
            vec![Arc::new(GatedProvider { gate: gate.clone() })],
        );
        let service =
            EnrichmentService::new_for_test(pool.clone(), gateway, EventBus::new(), handle.clone())
                .await
                .with_max_concurrent(1);
        let enrichment_pool = service.spawn_pool();

        let bus = EventBus::new();
        let orchestrator = ScanOrchestratorService::new(
            pool.clone(),
            ScannerService::with_event_bus(pool.clone(), bus.clone())
                .with_write_actor(handle.clone()),
            bus,
            Some(handle),
        )
        .with_enrichment_pool(enrichment_pool);

        orchestrator
            .run_pipeline(lib.id.clone(), Arc::new(AtomicBool::new(false)))
            .await
            .expect("pipeline should succeed");

        // run_pipeline returned after enqueuing, so 'running' must already be visible here.
        let running = library::find_by_id(&pool, lib.id.clone())
            .await
            .expect("find");
        assert_eq!(
            running.enrichment_status,
            PipelineStatus::Running,
            "running must be written before enqueue"
        );
        assert_eq!(running.enrichment_total, 1, "item total written at enqueue");

        // Release — workers drain and the run finalizes.
        gate.add_permits(10);
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let stored = library::find_by_id(&pool, lib.id.clone())
                .await
                .expect("find");
            if stored.enrichment_status == PipelineStatus::Done {
                assert_eq!(stored.enrichment_done, 1);
                assert_eq!(stored.enrichment_total, 1);
                assert_eq!(stored.enrichment_failed, 0);
                break;
            }
            if tokio::time::Instant::now() > deadline {
                panic!("enrichment never finalized to done");
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// Start rejects with Busy while any scan-fed pool is active; the walk registry
    /// still yields AlreadyScanning.
    #[tokio::test]
    async fn start_rejects_busy_background_pools() {
        use crate::services::{EnrichmentService, ProbeService};
        use mariner_providers::gateway::Gateway;

        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let (lib, _dir) = library_with_file(&pool, handle.clone()).await;

        let gateway = Gateway::new().with_match_providers(
            LibraryType::Movie,
            vec![Arc::new(mariner_providers::StubProvider::new())
                as Arc<dyn mariner_providers::MatchProvider>],
        );
        let svc =
            EnrichmentService::new_for_test(pool.clone(), gateway, EventBus::new(), handle.clone())
                .await
                .with_max_concurrent(1);
        let enrichment_pool = svc.spawn_pool();
        enrichment_pool.note_run_started(&lib.id);

        let orch = orchestrator(&pool, handle.clone(), EventBus::new())
            .await
            .with_enrichment_pool(enrichment_pool);
        let err = orch
            .start(lib.id.clone())
            .await
            .expect_err("enrichment active must reject");
        assert!(
            matches!(err, ScanOrchestratorError::Busy),
            "expected Busy for active enrichment, got {err:?}"
        );
        assert!(
            !orch.is_scanning(&lib.id),
            "a busy rejection must release the start claim"
        );

        let probe_svc = ProbeService::new_for_test(pool.clone(), 1, handle.clone()).await;
        // A started queue makes `has_workers` true; mark the run active directly.
        let queue = crate::services::ops::jobs::start_test_queue(
            vec![crate::services::ops::jobs::scheduler::probe_job(
                probe_svc.clone(),
            )],
            &db,
        )
        .await;
        let probe_svc = probe_svc.with_queue(queue);
        let _probe_run = probe_svc.note_run_started(&lib.id);
        let orch = orchestrator(&pool, handle.clone(), EventBus::new())
            .await
            .with_probe(probe_svc);
        let err = orch
            .start(lib.id.clone())
            .await
            .expect_err("probe active must reject");
        assert!(
            matches!(err, ScanOrchestratorError::Busy),
            "expected Busy for active probe, got {err:?}"
        );
        assert!(
            !orch.is_scanning(&lib.id),
            "a busy rejection must release the start claim"
        );

        let orch = orchestrator(&pool, db.handle.clone(), EventBus::new()).await;
        assert!(orch.registry.try_claim(lib.id.clone()).is_some());
        let err = orch.start(lib.id).await.expect_err("registry busy");
        assert!(matches!(err, ScanOrchestratorError::AlreadyScanning));
    }

    /// Change-aware enqueue: a completed run's permanent failures are not replayed on an
    /// unchanged re-scan, but an mtime change re-enqueues the item.
    #[tokio::test]
    async fn change_aware_rescan_does_not_replay_failures() {
        use crate::services::EnrichmentService;
        use mariner_db::models::PipelineStatus;
        use mariner_providers::gateway::Gateway;
        use mariner_providers::{
            MatchProvider, ProviderError, ProviderMetadata, ProviderSearchResult,
        };
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::time::Duration;

        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let (lib, dir) = library_with_file(&pool, handle.clone()).await;

        // Always fails (permanent no-match) and counts calls — the replay signal.
        struct CountingFailingProvider {
            calls: Arc<AtomicUsize>,
        }
        #[async_trait]
        impl MatchProvider for CountingFailingProvider {
            fn name(&self) -> &'static str {
                "counting-fail"
            }
            async fn search(
                &self,
                query: &str,
                _media_type: &LibraryType,
            ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
                self.calls.fetch_add(1, Ordering::SeqCst);
                Err(ProviderError::NotFound(query.to_string()))
            }
            async fn fetch_details(
                &self,
                _provider_id: &str,
            ) -> Result<ProviderMetadata, ProviderError> {
                unreachable!()
            }
        }
        let calls = Arc::new(AtomicUsize::new(0));
        let gateway = Gateway::new().with_match_providers(
            LibraryType::Movie,
            vec![Arc::new(CountingFailingProvider {
                calls: calls.clone(),
            })],
        );
        let service =
            EnrichmentService::new_for_test(pool.clone(), gateway, EventBus::new(), handle.clone())
                .await
                .with_max_concurrent(1);
        let enrichment_pool = service.spawn_pool();

        let bus = EventBus::new();
        let orchestrator = ScanOrchestratorService::new(
            pool.clone(),
            ScannerService::with_event_bus(pool.clone(), bus.clone())
                .with_write_actor(handle.clone()),
            bus,
            Some(handle),
        )
        .with_enrichment_pool(enrichment_pool);

        async fn await_done(pool: &SqlitePool, lib_id: &LibraryId) {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
            loop {
                let stored = library::find_by_id(pool, lib_id.clone())
                    .await
                    .expect("find");
                if stored.enrichment_status == PipelineStatus::Done {
                    return;
                }
                if tokio::time::Instant::now() > deadline {
                    panic!("enrichment never reached done");
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }

        // Run 1 — an idle status takes the full catch-up pass; the item fails permanently.
        orchestrator
            .run_pipeline(lib.id.clone(), Arc::new(AtomicBool::new(false)))
            .await
            .expect("run 1");
        await_done(&pool, &lib.id).await;
        let stored = library::find_by_id(&pool, lib.id.clone())
            .await
            .expect("find");
        assert_eq!(stored.enrichment_failed, 1, "run 1 failed the item");
        assert_eq!(
            calls.load(Ordering::SeqCst),
            1,
            "run 1 asked the provider once"
        );

        // Run 2 — unchanged re-scan finds nothing new: 0 work, no status write, no provider
        // call. Sleep so `started` (seconds) is strictly after run 1's updated_at.
        tokio::time::sleep(Duration::from_secs(2)).await;
        orchestrator
            .run_pipeline(lib.id.clone(), Arc::new(AtomicBool::new(false)))
            .await
            .expect("run 2");
        let stored = library::find_by_id(&pool, lib.id.clone())
            .await
            .expect("find");
        assert_eq!(
            stored.enrichment_status,
            PipelineStatus::Done,
            "prior summary stays"
        );
        assert_eq!(stored.enrichment_failed, 1, "no fresh failure batch");
        assert_eq!(
            calls.load(Ordering::SeqCst),
            1,
            "unchanged re-scan must not replay"
        );

        // Run 3 — the mtime change makes the since-bound re-enqueue exactly that item.
        tokio::time::sleep(Duration::from_secs(2)).await;
        std::fs::write(dir.path().join("movie.mkv"), b"changed content").expect("touch");
        orchestrator
            .run_pipeline(lib.id.clone(), Arc::new(AtomicBool::new(false)))
            .await
            .expect("run 3");
        await_done(&pool, &lib.id).await;
        assert_eq!(
            calls.load(Ordering::SeqCst),
            2,
            "changed file must be re-enqueued and retried"
        );
    }

    /// A TV scan enqueues one `Show` task per show and zero episode `Item` tasks:
    /// `enrichment_total` stays 0 and completion gates on `pending_shows`.
    #[tokio::test]
    async fn tv_scan_enqueues_show_tasks_only_not_episode_items() {
        use crate::services::EnrichmentService;
        use mariner_providers::gateway::Gateway;
        use mariner_providers::{
            MatchProvider, ProviderError, ProviderMediaType, ProviderMetadata, ProviderSearchResult,
        };
        use std::time::Duration;

        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let dir = TempDir::new().expect("temp dir");

        // Two shows, one episode each — two Show tasks, never episode Item tasks.
        let example_title = dir.path().join("Example Title").join("s01");
        let peaky = dir.path().join("Peaky Blinders").join("s01");
        fs::create_dir_all(&example_title).expect("create example_title dir");
        fs::create_dir_all(&peaky).expect("create peaky dir");
        fs::write(example_title.join("E01.mkv"), b"x").expect("write episode");
        fs::write(peaky.join("E01.mkv"), b"x").expect("write episode");

        let created = LibraryService::new(pool.clone())
            .with_write_actor(handle.clone())
            .create(
                "TV".into(),
                LibraryType::Tv,
                dir.path().to_string_lossy().into_owned(),
            )
            .await
            .expect("create library");

        // Gate search so the show tasks stay in flight and the enqueued shape is observable.
        let gate = Arc::new(tokio::sync::Semaphore::new(0));
        struct GatedTvProvider {
            gate: Arc<tokio::sync::Semaphore>,
        }
        #[async_trait]
        impl MatchProvider for GatedTvProvider {
            fn name(&self) -> &'static str {
                "gated-tv"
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
                    provider_id: "gated-tv-1".into(),
                    title: "Some Show".into(),
                    year: Some(2020),
                    media_type: ProviderMediaType::Tv,
                    poster_url: None,
                }])
            }
            async fn fetch_details(
                &self,
                _provider_id: &str,
            ) -> Result<ProviderMetadata, ProviderError> {
                Ok(ProviderMetadata {
                    provider_id: "gated-tv-1".into(),
                    title: "Some Show".into(),
                    year: Some(2020),
                    media_type: ProviderMediaType::Tv,
                    runtime: None,
                    overview: None,
                    poster_url: None,
                    provider: "gated-tv".into(),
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

        let gateway = Gateway::new().with_match_providers(
            LibraryType::Tv,
            vec![Arc::new(GatedTvProvider { gate: gate.clone() }) as Arc<dyn MatchProvider>],
        );
        let service =
            EnrichmentService::new_for_test(pool.clone(), gateway, EventBus::new(), handle.clone())
                .await
                .with_max_concurrent(2);
        let enrichment_pool = service.spawn_pool();

        let bus = EventBus::new();
        let orchestrator = ScanOrchestratorService::new(
            pool.clone(),
            ScannerService::with_event_bus(pool.clone(), bus.clone())
                .with_write_actor(handle.clone()),
            bus,
            Some(handle),
        )
        .with_enrichment_pool(enrichment_pool.clone());

        orchestrator
            .run_pipeline(created.library.id.clone(), Arc::new(AtomicBool::new(false)))
            .await
            .expect("pipeline should succeed");

        let shows = tv_show::find_by_library_id(&pool, created.library.id.clone())
            .await
            .expect("find shows");
        assert_eq!(shows.len(), 2, "two shows scaffolded");

        // One Show task per show, zero episode Item tasks: `enrichment_total` is the item
        // count (0) and the run gates on `pending_shows`.
        let lib = library::find_by_id(&pool, created.library.id.clone())
            .await
            .expect("find library");
        assert_eq!(lib.enrichment_status, PipelineStatus::Running);
        assert_eq!(lib.enrichment_total, 0, "no episode item tasks enqueued");
        assert_eq!(enrichment_pool.enqueued_total(&created.library.id), 0);
        assert_eq!(
            enrichment_pool.pending_shows(&created.library.id),
            2,
            "one Show task per scaffolded show"
        );

        // Release both searches; the run must finalize with the item counters untouched.
        gate.add_permits(2);
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let stored = library::find_by_id(&pool, created.library.id.clone())
                .await
                .expect("find");
            if stored.enrichment_status == PipelineStatus::Done {
                break;
            }
            if tokio::time::Instant::now() > deadline {
                panic!("show-only run never finalized");
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let stored = library::find_by_id(&pool, created.library.id)
            .await
            .expect("find");
        assert_eq!(stored.enrichment_done, 0);
        assert_eq!(stored.enrichment_total, 0);
        assert_eq!(stored.enrichment_failed, 0);
    }

    /// End-to-end: a TV scan routes through Show tasks and the show→season→episode tree
    /// lands metadata and provider ids on local episodes, item counters untouched.
    #[tokio::test]
    async fn tv_scan_show_tasks_write_episode_metadata_end_to_end() {
        use crate::events::BulkEnrichmentProgress;
        use crate::services::EnrichmentService;
        use mariner_db::models::media_metadata;
        use mariner_db::models::provider_id::{self, ProviderIdEntity};
        use mariner_providers::gateway::Gateway;
        use mariner_providers::types::{ProviderEpisode, ProviderRemoteId, ProviderSeason};
        use mariner_providers::{
            MatchProvider, ProviderError, ProviderMediaType, ProviderMetadata, ProviderSearchResult,
        };
        use std::time::Duration;

        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let dir = TempDir::new().expect("temp dir");

        let show_dir = dir.path().join("Example Title");
        let season_dir = show_dir.join("s01");
        fs::create_dir_all(&season_dir).expect("create dirs");
        fs::write(season_dir.join("E01.mkv"), b"x").expect("write episode");

        let created = LibraryService::new(pool.clone())
            .with_write_actor(handle.clone())
            .create(
                "TV".into(),
                LibraryType::Tv,
                dir.path().to_string_lossy().into_owned(),
            )
            .await
            .expect("create library");

        // Resolves the show and returns a full S1/E1 tree, the shape `enrich_show_full` needs.
        struct FullTvProvider;
        #[async_trait]
        impl MatchProvider for FullTvProvider {
            fn name(&self) -> &'static str {
                "full-tv"
            }
            async fn search(
                &self,
                _query: &str,
                _media_type: &LibraryType,
            ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
                Ok(vec![ProviderSearchResult {
                    provider_id: "full-tv-1".into(),
                    title: "Example Title".into(),
                    year: Some(2013),
                    media_type: ProviderMediaType::Tv,
                    poster_url: None,
                }])
            }
            async fn fetch_details(
                &self,
                _provider_id: &str,
            ) -> Result<ProviderMetadata, ProviderError> {
                Ok(ProviderMetadata {
                    provider_id: "full-tv-1".into(),
                    title: "Example Title".into(),
                    year: Some(2013),
                    media_type: ProviderMediaType::Tv,
                    overview: Some("Ragnar rises.".into()),
                    poster_url: Some("https://example.invalid/example_title.jpg".into()),
                    provider: "full-tv".into(),
                    seasons: vec![ProviderSeason {
                        season_number: 1,
                        name: Some("Season 1".into()),
                        episodes: vec![ProviderEpisode {
                            season_number: 1,
                            episode_number: 1,
                            name: Some("Rites of Passage".into()),
                            overview: Some("Ragnar seeks new lands.".into()),
                            provider_id: Some("full-tv-ep-1".into()),
                            remote_ids: vec![ProviderRemoteId {
                                source: "imdb".into(),
                                id: "tt1234567".into(),
                            }],
                            ..Default::default()
                        }],
                        ..Default::default()
                    }],
                    ..Default::default()
                })
            }
        }

        let gateway = Gateway::new().with_match_providers(
            LibraryType::Tv,
            vec![Arc::new(FullTvProvider) as Arc<dyn MatchProvider>],
        );
        // Progress subscribers run inline, after episode writes but before the
        // worker decrements pending_tasks. Hold that window open deliberately.
        struct ProgressGate {
            ticks: tokio::sync::mpsc::UnboundedSender<(LibraryId, bool, u64)>,
            resume: Arc<tokio::sync::Notify>,
        }
        #[async_trait]
        impl EventSubscriber for ProgressGate {
            fn interested_in(&self, event: &dyn DomainEvent) -> bool {
                event.as_any().is::<BulkEnrichmentProgress>()
            }

            async fn handle(&self, event: &dyn DomainEvent) {
                let tick = event
                    .as_any()
                    .downcast_ref::<BulkEnrichmentProgress>()
                    .unwrap();
                self.ticks
                    .send((
                        tick.library_id.clone(),
                        tick.run_complete,
                        tick.episodes_written,
                    ))
                    .unwrap();
                if !tick.run_complete {
                    self.resume.notified().await;
                }
            }
        }
        let (ticks, mut progress) = tokio::sync::mpsc::unbounded_channel();
        let resume = Arc::new(tokio::sync::Notify::new());
        let mut events = EventBus::new();
        events.subscribe(ProgressGate {
            ticks,
            resume: Arc::clone(&resume),
        });
        let service =
            EnrichmentService::new_for_test(pool.clone(), gateway, events, handle.clone())
                .await
                .with_max_concurrent(2);
        let enrichment_pool = service.spawn_pool();

        let bus = EventBus::new();
        let orchestrator = ScanOrchestratorService::new(
            pool.clone(),
            ScannerService::with_event_bus(pool.clone(), bus.clone())
                .with_write_actor(handle.clone()),
            bus,
            Some(handle),
        )
        .with_enrichment_pool(enrichment_pool);

        orchestrator
            .run_pipeline(created.library.id.clone(), Arc::new(AtomicBool::new(false)))
            .await
            .expect("pipeline should succeed");

        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        assert_eq!(
            tokio::time::timeout_at(deadline, progress.recv())
                .await
                .expect("show progress"),
            Some((created.library.id.clone(), false, 1))
        );
        let items = media_item::find_by_library_id(&pool, created.library.id.clone())
            .await
            .expect("find items");
        assert_eq!(items.len(), 1, "one episode item");
        media_metadata::find_by_media_item_id(&pool, items[0].id.clone())
            .await
            .expect("show task wrote episode metadata before progress");
        let running = library::find_by_id(&pool, created.library.id.clone())
            .await
            .expect("find");
        assert_eq!(running.enrichment_status, PipelineStatus::Running);

        let shows = tv_show::find_by_library_id(&pool, created.library.id.clone())
            .await
            .expect("find shows");
        assert_eq!(shows.len(), 1);
        assert_eq!(
            shows[0].poster_url.as_deref(),
            Some("https://example.invalid/example_title.jpg")
        );

        let show_rows = provider_id::find_ids_for_entity(
            &pool,
            ProviderIdEntity::Show,
            &shows[0].id.to_string(),
        )
        .await
        .expect("show ids");
        assert_eq!(show_rows.len(), 1, "canonical show id seeded");
        let ep_rows = provider_id::find_ids_for_entity(
            &pool,
            ProviderIdEntity::Episode,
            &items[0].id.to_string(),
        )
        .await
        .expect("episode ids");
        assert_eq!(
            ep_rows.len(),
            2,
            "canonical episode id + IMDb remote seeded"
        );

        resume.notify_one();
        assert_eq!(
            tokio::time::timeout_at(deadline, progress.recv())
                .await
                .expect("terminal progress"),
            Some((created.library.id.clone(), true, 1))
        );
        let stored = library::find_by_id(&pool, created.library.id)
            .await
            .expect("find");
        assert_eq!(stored.enrichment_status, PipelineStatus::Done);
        assert_eq!(stored.enrichment_episodes_written, 1);
        assert_eq!(stored.enrichment_failed, 0);
        assert_eq!(stored.enrichment_done, 0);
        assert_eq!(stored.enrichment_total, 0);
    }

    /// One bulk scan probe job covers every candidate even when the queued job
    /// cap is below the candidate count.
    #[tokio::test]
    async fn probe_pipeline_bulk_job_probes_all_candidates_under_queue_cap() {
        use crate::services::ProbeService;
        use mariner_media::probe::{ProbeError, ProbeRunner, ProbedTechnicalInfo};

        struct ImmediateProbeRunner;

        #[async_trait]
        impl ProbeRunner for ImmediateProbeRunner {
            async fn probe(
                &self,
                _path: &std::path::Path,
            ) -> Result<ProbedTechnicalInfo, ProbeError> {
                Ok(ProbedTechnicalInfo::default())
            }
        }

        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let dir = TempDir::new().expect("temp dir");
        fs::write(dir.path().join("a.mkv"), b"a").expect("write a");
        fs::write(dir.path().join("b.mkv"), b"b").expect("write b");
        let created = LibraryService::new(pool.clone())
            .with_write_actor(handle.clone())
            .create(
                "Movies".into(),
                LibraryType::Movie,
                dir.path().to_string_lossy().into_owned(),
            )
            .await
            .expect("create library");
        let lib_id = created.library.id;

        let probe = ProbeService::new_for_test(pool.clone(), 1, handle.clone())
            .await
            .with_runner(Arc::new(ImmediateProbeRunner));
        let queue = crate::services::QueueService::new(
            pool.clone(),
            crate::services::ExecutorRegistry::from_jobs(vec![
                crate::services::ops::jobs::scheduler::probe_job(probe.clone()),
                crate::services::ops::jobs::scheduler::probe_scan_job(probe.clone()),
            ]),
        )
        .with_write_actor(handle.clone())
        .with_config(crate::services::QueueConfig {
            max_concurrent: 4,
            retry_base_seconds: 0,
        })
        .with_max_queued_jobs(1);
        let probe = probe.with_queue(queue.clone());
        let probe_check = probe.clone();
        let bus = EventBus::new();
        let orchestrator = ScanOrchestratorService::new(
            pool.clone(),
            ScannerService::with_event_bus(pool.clone(), bus.clone())
                .with_write_actor(handle.clone()),
            bus,
            Some(handle),
        )
        .with_probe(probe);

        orchestrator
            .run_pipeline(lib_id.clone(), Arc::new(AtomicBool::new(false)))
            .await
            .expect("pipeline");
        queue.start().await.expect("queue starts");

        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        let stored = loop {
            let stored = library::find_by_id(&pool, lib_id.clone())
                .await
                .expect("find library");
            if stored.probe_status == PipelineStatus::Done {
                break stored;
            }
            assert!(
                tokio::time::Instant::now() <= deadline,
                "probe_status never reached done; last {:?}",
                stored.probe_status
            );
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        };
        assert_eq!(stored.probe_done, 2);
        assert_eq!(stored.probe_total, 2);
        let inactive_deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        while probe_check.active(&lib_id) {
            assert!(tokio::time::Instant::now() <= inactive_deadline);
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        let remaining = media_item::find_probe_needing_by_library_id(&pool, lib_id)
            .await
            .expect("probe candidates");
        assert!(remaining.is_empty(), "bulk job probed every candidate");
    }

    async fn library_with_files(
        pool: &SqlitePool,
        handle: WriteActorHandle,
        name: &str,
        count: usize,
    ) -> (Library, TempDir) {
        let dir = TempDir::new().expect("temp dir");
        for i in 0..count {
            fs::write(dir.path().join(format!("movie_{i:05}.mkv")), b"x").expect("write file");
        }
        let created = LibraryService::new(pool.clone())
            .with_write_actor(handle)
            .create(
                name.into(),
                LibraryType::Movie,
                dir.path().to_string_lossy().into_owned(),
            )
            .await
            .expect("create library");
        (created.library, dir)
    }

    #[tokio::test]
    async fn concurrent_library_scans_probe_every_candidate_above_queue_cap() {
        use crate::services::ProbeService;
        use crate::services::ops::jobs::scheduler::{probe_job, probe_scan_job};
        use mariner_media::probe::{ProbeError, ProbeRunner, ProbedTechnicalInfo};
        use std::path::Path;
        use std::sync::atomic::AtomicUsize;

        struct CountingRunner {
            calls: Arc<AtomicUsize>,
            active: Arc<AtomicUsize>,
            max_active: Arc<AtomicUsize>,
        }
        #[async_trait::async_trait]
        impl ProbeRunner for CountingRunner {
            async fn probe(&self, _path: &Path) -> Result<ProbedTechnicalInfo, ProbeError> {
                let current = self.active.fetch_add(1, Ordering::SeqCst) + 1;
                self.max_active.fetch_max(current, Ordering::SeqCst);
                self.calls.fetch_add(1, Ordering::SeqCst);
                tokio::time::sleep(std::time::Duration::from_millis(1)).await;
                self.active.fetch_sub(1, Ordering::SeqCst);
                Ok(ProbedTechnicalInfo::default())
            }
        }

        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let (movies, _movies_dir) = library_with_files(&pool, handle.clone(), "Movies", 525).await;
        let (shows, _shows_dir) = library_with_files(&pool, handle.clone(), "Shows", 525).await;
        let calls = Arc::new(AtomicUsize::new(0));
        let active = Arc::new(AtomicUsize::new(0));
        let max_active = Arc::new(AtomicUsize::new(0));
        let probe_svc = ProbeService::new_for_test(pool.clone(), 3, handle.clone())
            .await
            .with_runner(Arc::new(CountingRunner {
                calls: calls.clone(),
                active,
                max_active: max_active.clone(),
            }));
        let probe_for_count = probe_svc.clone();
        let queue = crate::services::ops::jobs::start_test_queue(
            vec![
                probe_job(probe_svc.clone()),
                probe_scan_job(probe_svc.clone()),
            ],
            &db,
        )
        .await;
        let probe_svc = probe_svc.with_queue(queue.clone());
        let orch = orchestrator(&pool, handle, EventBus::new())
            .await
            .with_probe(probe_svc);

        let (movies_result, shows_result) = tokio::join!(
            orch.run_pipeline(movies.id.clone(), Arc::new(AtomicBool::new(false))),
            orch.run_pipeline(shows.id.clone(), Arc::new(AtomicBool::new(false))),
        );
        movies_result.expect("movies pipeline");
        shows_result.expect("shows pipeline");

        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(30);
        let (stored_movies, stored_shows) = loop {
            let stored_movies = library::find_by_id(&pool, movies.id.clone())
                .await
                .expect("find movies");
            let stored_shows = library::find_by_id(&pool, shows.id.clone())
                .await
                .expect("find shows");
            if stored_movies.probe_status == PipelineStatus::Done
                && stored_shows.probe_status == PipelineStatus::Done
            {
                break (stored_movies, stored_shows);
            }
            if tokio::time::Instant::now() > deadline {
                panic!(
                    "probes never finished: movies={:?} shows={:?}",
                    stored_movies.probe_status, stored_shows.probe_status
                );
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        };
        assert_eq!(stored_movies.probe_done, 525);
        assert_eq!(stored_movies.probe_total, 525);
        assert_eq!(stored_shows.probe_done, 525);
        assert_eq!(stored_shows.probe_total, 525);
        assert_eq!(calls.load(Ordering::SeqCst), 1_050);
        assert!(max_active.load(Ordering::SeqCst) <= 3);
        assert_eq!(
            probe_for_count
                .scan_candidate_count(&movies.id)
                .await
                .expect("count movies"),
            0
        );
        assert_eq!(
            probe_for_count
                .scan_candidate_count(&shows.id)
                .await
                .expect("count shows"),
            0
        );

        let job_deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        let scan_jobs = loop {
            let (scan_jobs, _) = queue
                .list(mariner_db::models::job::JobFilter {
                    kind: Some(crate::services::PROBE_SCAN_JOB_KIND.to_owned()),
                    ..mariner_db::models::job::JobFilter::default()
                })
                .await
                .expect("list scan jobs");
            if scan_jobs.len() == 2
                && scan_jobs
                    .iter()
                    .all(|job| job.status == crate::JobStatus::Succeeded)
            {
                break scan_jobs;
            }
            assert!(
                tokio::time::Instant::now() <= job_deadline,
                "bulk scan jobs never reached Succeeded"
            );
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        };
        assert_eq!(scan_jobs.len(), 2, "one bulk scan job per library");
        let (item_jobs, _) = queue
            .list(mariner_db::models::job::JobFilter {
                kind: Some(crate::services::PROBE_JOB_KIND.to_owned()),
                ..mariner_db::models::job::JobFilter::default()
            })
            .await
            .expect("list item jobs");
        assert!(item_jobs.is_empty(), "no per-item scan probe jobs");
    }
}
