//! Scan orchestration — runs the full pipeline for one library.
//!
//! The [`ScannerService`] owns the single-library filesystem walk. After the
//! walk, items are enqueued into independent background worker pools for
//! enrichment, probing, and trickplay — the scan completes immediately.
//! Each pool has its own concurrency and publishes SSE progress events.
//!
//! Pipeline: `ScanStarted` → walk (`ScanWalkProgress`) → enqueue into pools
//! → `ScanCompleted`. Cancellation is cooperative via an [`Arc<AtomicBool>`]
//! checked at the walk phase boundary.

use crate::domain::LibraryId;
use crate::events::{EventBus, ScanCompleted, ScanStarted, ScanWalkProgress};
use crate::models::library;
use crate::models::media_item;
use crate::models::tv_show;
use crate::models::{LibraryType, NewLibrary};

// Re-imported for tests below.
#[allow(unused_imports)]
use crate::models::{PipelineStatus, ScanStatus};
use crate::scanner::{ScanError, ScannerService};
use crate::services::trickplay::TrickplayWorkerPool;
use crate::services::{EnrichmentTask, EnrichmentWorkerPool};
use crate::services::{ProbeTask, ProbeWorkerPool};
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WriteCommand};
use futures_util::FutureExt;
use sqlx::SqlitePool;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use thiserror::Error;

/// Errors from scan orchestration.
#[derive(Error, Debug)]
pub enum ScanOrchestratorError {
    /// A scan pipeline is already running for this library.
    #[error("a scan is already running for this library")]
    AlreadyScanning,
    /// A background pool (enrichment/probe/trickplay) is still active for this
    /// library — the pipeline must not be re-triggered until it drains.
    #[error("a scan is already running for this library — enrichment/probing/trickplay still in progress")]
    Busy,
    /// No scan pipeline is running for this library.
    #[error("no scan is running for this library")]
    NotScanning,
    /// The library has no root path set (pre-1.0 row without a path).
    #[error("library path is not set — add a path before scanning")]
    PathUnset,
    /// A repository/domain-model error.
    #[error(transparent)]
    Model(#[from] crate::models::ModelError),
    /// A scanner (walk) error.
    #[error(transparent)]
    Scan(#[from] ScanError),
    /// An enrichment error (surfaced only when the pipeline itself must fail;
    /// enrichment phase failures are normally recorded and swallowed).
    #[error(transparent)]
    Enrichment(#[from] crate::services::EnrichmentError),
}

/// Registry of in-flight scans: one cancellation flag per library.
///
/// Single-process server, so an in-process map is sufficient. Entries are
/// removed when the pipeline finishes (success or failure).
#[derive(Clone, Default)]
pub struct ScanRegistry {
    running: Arc<std::sync::Mutex<HashMap<LibraryId, Arc<AtomicBool>>>>,
}

impl ScanRegistry {
    /// Whether a scan is currently running for the library.
    pub fn is_running(&self, library_id: &LibraryId) -> bool {
        self.running
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .contains_key(library_id)
    }

    /// Request cancellation of the running scan for a library.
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

    fn insert(&self, library_id: LibraryId) -> Arc<AtomicBool> {
        let flag = Arc::new(AtomicBool::new(false));
        self.running
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(library_id, flag.clone());
        flag
    }

    fn remove(&self, library_id: &LibraryId) {
        self.running
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(library_id);
    }
}

/// Summary of a config-path import.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConfigImportReport {
    /// Libraries created at first boot (and scanned once).
    pub created: usize,
    /// Paths that already had a library row — skipped, not re-scanned.
    pub skipped: usize,
}

/// Scan pipeline orchestration.
#[derive(Clone)]
pub struct ScanOrchestratorService {
    pool: SqlitePool,
    scanner: ScannerService,
    enrichment_pool: Option<EnrichmentWorkerPool>,
    probe_pool: Option<ProbeWorkerPool>,
    trickplay_pool: Option<TrickplayWorkerPool>,
    events: EventBus,
    registry: ScanRegistry,
    write_actor: Option<WriteActorHandle>,
}

impl ScanOrchestratorService {
    /// Create the orchestrator. `events` must be the fully-populated bus (all
    /// subscribers registered) so pipeline events reach SSE/webhook/feed.
    /// Pools are attached via the builder methods below.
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
            probe_pool: None,
            trickplay_pool: None,
            events,
            registry: ScanRegistry::default(),
            write_actor,
        }
    }

    /// Attach an enrichment worker pool (metacore).
    pub fn with_enrichment_pool(mut self, pool: EnrichmentWorkerPool) -> Self {
        self.enrichment_pool = Some(pool);
        self
    }

    /// Attach a probe worker pool (ffprobe).
    pub fn with_probe_pool(mut self, pool: ProbeWorkerPool) -> Self {
        self.probe_pool = Some(pool);
        self
    }

    /// Attach a trickplay worker pool — used only for the re-scan busy gate
    /// (Step 6); the orchestrator never enqueues trickplay (probe feeds it).
    pub fn with_trickplay_pool(mut self, pool: TrickplayWorkerPool) -> Self {
        self.trickplay_pool = Some(pool);
        self
    }

    /// Attach a WriteActor handle to both this orchestrator and its inner
    /// scanner. Called from `main.rs` and test helpers.
    pub fn with_write_actor(mut self, handle: WriteActorHandle) -> Self {
        self.write_actor = Some(handle.clone());
        self.scanner = self.scanner.with_write_actor(handle);
        self
    }

    /// Whether a scan is currently running for the library.
    pub fn is_scanning(&self, library_id: &LibraryId) -> bool {
        self.registry.is_running(library_id)
    }

    /// Start a scan pipeline in the background.
    ///
    /// Validates synchronously so the route can return 404 (unknown library),
    /// 422 (path unset) and 409 (already running) before any work is spawned.
    pub async fn start(&self, library_id: LibraryId) -> Result<(), ScanOrchestratorError> {
        let library = library::find_by_id(&self.pool, library_id.clone()).await?;
        if library.path.is_empty() {
            return Err(ScanOrchestratorError::PathUnset);
        }
        if self.registry.is_running(&library_id) {
            return Err(ScanOrchestratorError::AlreadyScanning);
        }
        // Background pools (enrichment/probe/trickplay) still active → the
        // pipeline must not be re-triggered (Step 6). The walk registry covers
        // only the walk, which finishes in ms — without this gate a re-scan
        // would re-enqueue mid-run.
        if self
            .enrichment_pool
            .as_ref()
            .is_some_and(|p| p.active(&library_id))
            || self
                .probe_pool
                .as_ref()
                .is_some_and(|p| p.active(&library_id))
            || self
                .trickplay_pool
                .as_ref()
                .is_some_and(|p| p.active(&library_id))
        {
            return Err(ScanOrchestratorError::Busy);
        }

        let cancel = self.registry.insert(library_id.clone());
        let this = self.clone();
        let cleanup_id = library_id.clone();
        tokio::spawn(async move {
            // catch_unwind: a panic in run_pipeline must still clean up the
            // registry entry, or the library would be stuck as "scanning"
            // until the next server restart.
            let outcome = std::panic::AssertUnwindSafe(this.run_pipeline(library_id, cancel))
                .catch_unwind()
                .await;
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
                    // The scan_status may still be 'scanning' in the DB; reset
                    // it so the library isn't permanently stuck.
                    if let Some(ref wa) = this.write_actor {
                        let (tx, rx) = tokio::sync::oneshot::channel();
                        let _ = wa.send_low(WriteCommand::GenericUpdate {
                            table: TableName::Libraries,
                            set_columns: vec!["scan_status"],
                            set_values: vec![SqlValue::text("idle")],
                            filter_columns: vec!["id"],
                            filter_values: vec![SqlValue::text(cleanup_id.as_str())],
                            reply: tx,
                        });
                        if let Ok(Err(e)) = rx.await {
                            tracing::error!(library_id = %cleanup_id, error = %e, "failed to reset scan_status after panic");
                        }
                    }
                }
            }
        });
        Ok(())
    }

    /// Request cancellation of the running scan for a library (cooperative —
    /// takes effect at the next phase boundary or inside the enrichment loop).
    pub fn cancel(&self, library_id: &LibraryId) -> Result<(), ScanOrchestratorError> {
        self.registry.request_cancel(library_id)
    }

    /// Set the scan_status column on a library via the WriteActor.
    /// Fire-and-forget: logs errors but does not propagate them.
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
            .is_err()
        {
            tracing::error!(library_id = %library_id, "write_actor not running — scan_status not updated");
            return;
        }
        if let Ok(Err(e)) = rx.await {
            tracing::error!(library_id = %library_id, status = %status, error = %e, "scan_status update failed");
        }
    }

    /// Record scan completion in the libraries row via the WriteActor.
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
            .is_err()
        {
            tracing::error!(library_id = %library_id, "write_actor not running — scan_completed not recorded");
            return;
        }
        if let Ok(Err(e)) = rx.await {
            tracing::error!(library_id = %library_id, error = %e, "record_scan_completed failed");
        }
    }

    /// Set a background-pipeline status column (enrichment_*/probe_*) plus the
    /// enqueue-snapshot counters on a library via the WriteActor. Fire-and-
    /// forget: logs errors but does not propagate them. Mirrors
    /// [`write_scan_status`](Self::write_scan_status).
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

    /// Run the full pipeline synchronously — used by tests and internally by
    /// [`start`](Self::start). Publishes `ScanStarted` / `ScanWalkProgress` /
    /// `ScanCompleted`, persists `scan_status` and `last_scan_at`.
    ///
    /// An enrichment-phase failure is logged and swallowed (the scan itself
    /// succeeded and `last_scan_at` still records); a walk failure resets the
    /// status and propagates.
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

        self.write_scan_status(&library_id, "scanning").await;
        self.events
            .publish(&ScanStarted {
                library_id: library_id.clone(),
            })
            .await;

        // Walk phase — forward progress from the sync scanner callback to the
        // async event bus via a bounded channel (progress is a throttle: a
        // stalled bus drops samples, never grows the queue without bound).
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
            .scan_library_with_progress(&library, &root, move |progress| {
                // try_send: when the bus is stalled, dropping a progress
                // sample is correct — the next one supersedes it.
                let _ = progress_tx.try_send(progress);
            })
            .await;

        drop(tx);
        let _ = forwarder.await;

        let scan = match scan_result {
            Ok(report) => report,
            Err(e) => {
                self.write_scan_status(&library_id, "idle").await;
                return Err(e.into());
            }
        };

        // Post-walk: enqueue items into configured background worker pools.
        // The scan completes immediately after enqueuing. Each pool's run is
        // stamped 'running' (with its enqueue-snapshot counters) BEFORE tasks
        // are enqueued — both go through the serial WriteActor, so the
        // 'running' write is guaranteed to land before any worker completion
        // write. A 0-work pool leaves the previous run's summary untouched
        // (it is the last completed run's final counters, like last_scan_at).
        // Note: trickplay is NOT enqueued here — it's fed by the probe pool
        // (each successfully probed item is automatically enqueued for
        // sprite generation, eliminating the timing race).
        if !cancel.load(Ordering::Relaxed) {
            // Enrichment pool: only items that need metadata — and, after the
            // first completed run, only items/shows new or changed this scan
            // (Step 7: permanent failures are no longer replayed on unchanged
            // re-scans). A never-completed status (idle, or a crash reset)
            // takes the full catch-up pass.
            if let Some(ref pool) = self.enrichment_pool {
                // TV libraries enrich SHOW-first (one `EnrichShowFull` task per
                // show yields the whole season→episode tree), so they do NOT
                // enqueue per-episode `Item` tasks for linked episodes. The one
                // exception is files that never parsed into a show (no
                // `season_id`): they have no show task to ride on, so they keep
                // a per-item task tail. Non-TV (movie/music) keeps the full
                // per-item path.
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
                        // TV: only files that never parsed into a show (no
                        // `season_id`) — linked episodes ride their Show task.
                        // Non-TV (movie/music): everything enrichable.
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

                // TV libraries: enqueue shows that need enrichment (missing
                // poster or seasons with NULL name from re-scan), with the
                // same change-aware split bound.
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
                if item_count + show_count > 0 && pool.has_workers() {
                    pool.note_run_started(&library_id);
                    // Write BEFORE enqueue: both go through the serial
                    // WriteActor, so the 'running' stamp is guaranteed to
                    // land before any worker completion write. The persisted
                    // enrichment_total is the ITEM count (progress-event-
                    // consistent); shows ride on pending_shows in-memory so
                    // completion is gated on them without polluting the item
                    // counters.
                    self.write_pipeline_status(
                        &library_id,
                        "enrichment",
                        "running",
                        0,
                        item_count as i64,
                        0,
                    )
                    .await;
                    let _ = pool.enqueue(item_tasks).await;
                    let _ = pool.enqueue(show_tasks).await;
                    tracing::info!(
                        %library_id,
                        items = item_count,
                        shows = show_count,
                        "scan: {} items + {} shows enqueued for enrichment",
                        item_count,
                        show_count
                    );
                }
                // work == 0 → no status change; the previous run's summary
                // stays (it is the last completed run's final counters).
            }

            // Probe pool: only items that need probing (no technical_info row,
            // or their mtime changed since the last probe) — already
            // freshness-aware, so an unchanged re-scan naturally enqueues 0.
            if let Some(ref pool) = self.probe_pool {
                let items_to_probe =
                    media_item::find_probe_needing_by_library_id(&self.pool, library_id.clone())
                        .await?;
                let count = items_to_probe.len();
                if count > 0 && pool.has_workers() {
                    pool.note_run_started(&library_id);
                    self.write_pipeline_status(&library_id, "probe", "running", 0, count as i64, 0)
                        .await;
                    let tasks: Vec<ProbeTask> = items_to_probe
                        .iter()
                        .map(|item| ProbeTask {
                            library_id: library_id.clone(),
                            item_id: item.id.clone(),
                            path: item.path.clone(),
                            mtime: item.mtime,
                            generation: 0,
                        })
                        .collect();
                    pool.enqueue(tasks).await;

                    tracing::info!(
                        %library_id,
                        items = count as u64,
                        enrichment = self.enrichment_pool.is_some(),
                        probe = true,
                        "scan: {} items enqueued into background worker pools",
                        count
                    );
                }
            }
        }

        let finished = crate::util::now_secs()?;
        self.write_scan_completed(&library_id, finished).await;

        self.events
            .publish(&ScanCompleted {
                library_id,
                scan,
                duration_secs: finished.saturating_sub(started) as u64,
                trickplay_enqueued: 0,
            })
            .await;

        Ok(())
    }

    /// Register config-declared root paths as libraries at first boot and scan
    /// each newly-created library once. Existing rows (matched by path) are
    /// skipped, so a second boot does not re-scan or duplicate anything.
    pub async fn import_config_paths(
        &self,
        paths: &[std::path::PathBuf],
    ) -> Result<ConfigImportReport, ScanOrchestratorError> {
        let mut report = ConfigImportReport {
            created: 0,
            skipped: 0,
        };

        for path in paths {
            // Normalize so `/media/movies` and `/media/movies/` match the same
            // row — a trailing slash (tab-completion habit) would otherwise
            // duplicate the library on the next boot and collide on the
            // unique `libraries.name` below.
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
                    // Type heuristic from the folder name; "Other" libraries
                    // scan nothing, so the admin is logged a reminder below.
                    let r#type = crate::services::library::guess_library_type(&name);
                    let now = crate::util::now_secs()?;
                    let new_lib = NewLibrary {
                        name,
                        r#type,
                        path: path_str,
                        trickplay_enabled: true,
                        created_at: now,
                        updated_at: now,
                    };
                    let wa = match &self.write_actor {
                        Some(wa) => wa,
                        None => {
                            return Err(crate::models::ModelError::DatabaseError(
                                "write_actor required to create library".to_owned(),
                            )
                            .into());
                        }
                    };
                    let lib = match library::insert(wa, &new_lib).await {
                        Ok(lib) => lib,
                        Err(crate::models::ModelError::DuplicateLibrary(_)) => {
                            tracing::warn!(
                                path = %new_lib.path,
                                "skipping configured library path — a library with this name already exists"
                            );
                            continue;
                        }
                        Err(e) => return Err(e.into()),
                    };
                    report.created += 1;
                    if r#type == crate::models::LibraryType::Other {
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
    use crate::models::media_item;
    use crate::models::{Library, LibraryType};
    use crate::services::LibraryService;
    use crate::test_support;
    use async_trait::async_trait;
    use std::fs;
    use std::sync::Mutex;
    use tempfile::TempDir;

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

        // The file was inserted.
        let items = media_item::find_scan_preload_by_library_id(&pool, lib.id.clone())
            .await
            .expect("preload");
        assert_eq!(items.len(), 1);

        // Status is idle again and the scan is recorded.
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

        // Hold a registry entry to simulate an in-flight scan deterministically
        // (a real background scan could finish before the second call).
        orchestrator.registry.insert(lib.id.clone());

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
            ScanOrchestratorError::Model(crate::models::ModelError::LibraryNotFound(_))
        ));

        // A row without a path (pre-1.0 backfill) cannot be scanned yet.
        let lib = test_support::seed_library(&db.handle, "No Path", LibraryType::Movie, "").await;
        let err = orchestrator.start(lib.id).await.expect_err("no path");
        assert!(matches!(err, ScanOrchestratorError::PathUnset));
    }

    #[tokio::test]
    async fn cancel_requires_a_running_scan() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let (lib, _media_dir) = library_with_file(&pool, handle.clone()).await;
        let orchestrator = orchestrator(&pool, handle, EventBus::new()).await;

        let err = orchestrator.cancel(&lib.id).expect_err("nothing running");
        assert!(matches!(err, ScanOrchestratorError::NotScanning));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn import_config_paths_creates_and_scans_once() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let dir = TempDir::new().expect("temp dir");
        // The type heuristic reads the folder name — a random temp dir name
        // would guess "other" and scan nothing, so use a hinting subfolder.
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

        // Second boot WITHOUT the slash — the normalized path matches the row,
        // so it is skipped rather than duplicated (and the name stays unique).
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

        // A second path with the same basename must be skipped with a warning,
        // not abort the import — the count stays at one library.
        let second = orchestrator
            .import_config_paths(&[movies_b])
            .await
            .expect("second import must not abort");
        assert_eq!(second.created, 0);
        assert_eq!(second.skipped, 0);
        assert_eq!(library::count(&pool).await.expect("count"), 1);
    }

    /// Integration test: full production path — walk → enqueue into
    /// enrichment pool → workers process items asynchronously.
    #[tokio::test]
    async fn pipeline_with_enrichment_pool_enqueues_and_enriches() {
        use crate::metadata::gateway::Gateway;
        use crate::metadata::{
            MatchProvider, ProviderError, ProviderMediaType, ProviderMetadata, ProviderSearchResult,
        };
        use crate::models::media_metadata;
        use crate::services::EnrichmentService;

        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let (lib, _dir) = library_with_file(&pool, handle.clone()).await;

        // Provider that succeeds immediately.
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

    /// The post-walk enqueue writes 'running' + the item total BEFORE tasks are
    /// enqueued (Step 3), and the pool finalizes 'done' with the final counters
    /// once workers drain (Step 4).
    #[tokio::test]
    async fn pipeline_stamps_running_then_done_with_final_counters() {
        use crate::metadata::gateway::Gateway;
        use crate::metadata::{
            MatchProvider, ProviderError, ProviderMediaType, ProviderMetadata, ProviderSearchResult,
        };
        use crate::services::EnrichmentService;
        use std::time::Duration;

        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let (lib, _dir) = library_with_file(&pool, handle.clone()).await;

        // A provider that blocks in search until we release it, keeping the
        // single task in flight so 'running' is observable after run_pipeline.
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

        // run_pipeline returns immediately after enqueuing — the 'running'
        // stamp must already be visible (workers are blocked on the gate).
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

    /// Step 6: start() rejects with Busy while any background pool is active —
    /// enrichment (run_active), probe (run_active), and trickplay
    /// (counter-derived). The walk registry still yields AlreadyScanning.
    #[tokio::test]
    async fn start_rejects_busy_background_pools() {
        use crate::metadata::gateway::Gateway;
        use crate::services::{EnrichmentService, ProbeService, TrickplayService};
        use crate::trickplay::TrickplayRunner;

        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let (lib, _dir) = library_with_file(&pool, handle.clone()).await;

        // --- enrichment pool active (run_active, no tasks needed) ---
        let gateway = Gateway::new().with_match_providers(
            LibraryType::Movie,
            vec![Arc::new(crate::metadata::StubProvider::new())
                as Arc<dyn crate::metadata::MatchProvider>],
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

        // --- probe pool active ---
        let probe_svc = ProbeService::new_for_test(pool.clone(), 1, handle.clone()).await;
        let probe_pool = probe_svc.spawn_pool();
        probe_pool.note_run_started(&lib.id);
        let orch = orchestrator(&pool, handle.clone(), EventBus::new())
            .await
            .with_probe_pool(probe_pool);
        let err = orch
            .start(lib.id.clone())
            .await
            .expect_err("probe active must reject");
        assert!(
            matches!(err, ScanOrchestratorError::Busy),
            "expected Busy for active probe, got {err:?}"
        );

        // --- trickplay pool active (counter-derived: an in-flight task) ---
        let gate = Arc::new(tokio::sync::Semaphore::new(0));
        struct GatedRunner {
            gate: Arc<tokio::sync::Semaphore>,
        }
        #[async_trait]
        impl TrickplayRunner for GatedRunner {
            async fn generate_sprite(
                &self,
                _input: &std::path::Path,
                _output: &std::path::Path,
                _tile_rows: u32,
            ) -> Result<bool, crate::trickplay::TrickplayError> {
                let _permit =
                    self.gate.acquire().await.map_err(|_| {
                        crate::trickplay::TrickplayError::SpawnError("closed".into())
                    })?;
                Ok(false)
            }
            fn uses_hwaccel(&self) -> bool {
                false
            }
        }
        let cache = tempfile::TempDir::new().expect("temp dir");
        let trickplay_svc = TrickplayService::new(
            pool.clone(),
            Arc::new(GatedRunner { gate: gate.clone() }),
            cache.path().to_path_buf(),
            10,
            320,
            180,
            10,
            1,
            EventBus::new(),
        );
        let trickplay_pool = trickplay_svc.spawn_pool();
        // A task that stays in flight (gated) → enqueued > processed. Seed
        // technical_info (duration) first so generate_if_needed reaches the
        // gated runner instead of failing fast with NoDuration.
        let item = crate::test_support::seed_media_item(&handle, &lib.id, "/v/trick.mkv").await;
        let probed = crate::probe::ProbedTechnicalInfo {
            container: Some("matroska,webm".into()),
            video_codec: Some("h264".into()),
            audio_codec: Some("aac".into()),
            resolution_width: Some(1920),
            resolution_height: Some(1080),
            duration_seconds: Some(125.0),
            audio_tracks: vec![],
            subtitle_tracks: vec![],
        };
        crate::models::technical_info::store_probe_result(&pool, &handle, item.id.clone(), &probed)
            .await
            .expect("store probe result");
        trickplay_pool
            .enqueue(vec![crate::services::TrickplayTask {
                item_id: item.id,
                library_id: lib.id.clone(),
                path: std::path::PathBuf::from(&item.path),
                mtime: item.mtime,
                generation: 0,
            }])
            .await;
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            if trickplay_pool.active(&lib.id) {
                break;
            }
            if tokio::time::Instant::now() > deadline {
                panic!("trickplay task never became in-flight");
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }

        let orch = orchestrator(&pool, handle, EventBus::new())
            .await
            .with_trickplay_pool(trickplay_pool);
        let err = orch
            .start(lib.id.clone())
            .await
            .expect_err("trickplay active must reject");
        assert!(
            matches!(err, ScanOrchestratorError::Busy),
            "expected Busy for active trickplay, got {err:?}"
        );

        // --- walk registry still wins with AlreadyScanning ---
        let orch = orchestrator(&pool, db.handle.clone(), EventBus::new()).await;
        orch.registry.insert(lib.id.clone());
        let err = orch.start(lib.id).await.expect_err("registry busy");
        assert!(matches!(err, ScanOrchestratorError::AlreadyScanning));
    }

    /// Step 7: change-aware enrichment enqueue — a completed run's permanent
    /// failures are NOT replayed on an unchanged re-scan, but an mtime change
    /// re-enqueues the item. First scan (never done) takes the full pass.
    #[tokio::test]
    async fn change_aware_rescan_does_not_replay_failures() {
        use crate::metadata::gateway::Gateway;
        use crate::metadata::{
            MatchProvider, ProviderError, ProviderMetadata, ProviderSearchResult,
        };
        use crate::models::PipelineStatus;
        use crate::services::EnrichmentService;
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::time::Duration;

        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let (lib, dir) = library_with_file(&pool, handle.clone()).await;

        // A provider that always fails (permanent TMDb no-match) and counts
        // how many times it was asked — the replay signal.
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

        // Run 1 — status idle → full catch-up pass; the item is enqueued and
        // fails permanently.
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

        // Run 2 — unchanged re-scan after a completed run → since-bound finds
        // nothing new → 0 work, no status write, no provider call (no replay).
        // Sleep so `started` (seconds granularity) is strictly after run 1's
        // walk-stamped updated_at.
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

        // Run 3 — the file changes (mtime) → the scanner stamps updated_at=now
        // → the since-bound re-enqueues exactly that item.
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

    /// Phase 4: a TV library scan enqueues one `Show` task per show and ZERO
    /// episode `Item` tasks — the item counters and persisted
    /// `enrichment_total` stay at 0, and the run gates on `pending_shows` (D7).
    #[tokio::test]
    async fn tv_scan_enqueues_show_tasks_only_not_episode_items() {
        use crate::metadata::gateway::Gateway;
        use crate::metadata::{
            MatchProvider, ProviderError, ProviderMediaType, ProviderMetadata, ProviderSearchResult,
        };
        use crate::services::EnrichmentService;
        use std::time::Duration;

        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let handle = db.handle.clone();
        let dir = TempDir::new().expect("temp dir");

        // Two shows, one episode each — the TV scan scaffolds 2 shows and must
        // enqueue 2 Show tasks (never 2 episode Item tasks).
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

        // Gate the provider's search so the show tasks stay in flight — the
        // enqueued shape is observable before the pool drains.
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

        // Two shows were scaffolded from the two episode files.
        let shows = tv_show::find_by_library_id(&pool, created.library.id.clone())
            .await
            .expect("find shows");
        assert_eq!(shows.len(), 2, "two shows scaffolded");

        // The flip: one Show task per show, ZERO episode Item tasks. The
        // persisted enrichment_total is the ITEM count — it must be 0 — and
        // the run is gated on pending_shows (both shows are blocked in search).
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

        // Release both gated searches; the run must finalize with the item
        // counters untouched (done(0,0,0)).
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

    /// Phase 4 end-to-end: a TV scan routes through Show tasks, and the
    /// full show→season→episode tree lands metadata + provider ids on the
    /// local episodes (the `enrich_show_full` write path) — with the item
    /// counters untouched (D7).
    #[tokio::test]
    async fn tv_scan_show_tasks_write_episode_metadata_end_to_end() {
        use crate::metadata::gateway::Gateway;
        use crate::metadata::types::{ProviderEpisode, ProviderRemoteId, ProviderSeason};
        use crate::metadata::{
            MatchProvider, ProviderError, ProviderMediaType, ProviderMetadata, ProviderSearchResult,
        };
        use crate::models::media_metadata;
        use crate::models::provider_id::{self, ProviderIdEntity};
        use crate::services::EnrichmentService;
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

        // A provider that resolves the show and returns a full S1/E1 tree —
        // the shape `enrich_show_full` needs to write episode metadata.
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
        .with_enrichment_pool(enrichment_pool);

        orchestrator
            .run_pipeline(created.library.id.clone(), Arc::new(AtomicBool::new(false)))
            .await
            .expect("pipeline should succeed");

        // Poll until the episode carries metadata written by the Show task.
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        let items = loop {
            let current = media_item::find_by_library_id(&pool, created.library.id.clone())
                .await
                .expect("find items");
            let mut all_written = !current.is_empty();
            for item in &current {
                let meta = media_metadata::find_optional_by_media_item_id(&pool, item.id.clone())
                    .await
                    .expect("query metadata");
                if meta.is_none() {
                    all_written = false;
                }
            }
            if all_written {
                break current;
            }
            if tokio::time::Instant::now() > deadline {
                panic!("show task never wrote episode metadata");
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        };
        assert_eq!(items.len(), 1, "one episode item");

        // The show row itself was updated with the provider metadata.
        let shows = tv_show::find_by_library_id(&pool, created.library.id.clone())
            .await
            .expect("find shows");
        assert_eq!(shows.len(), 1);
        assert_eq!(
            shows[0].poster_url.as_deref(),
            Some("https://example.invalid/example_title.jpg")
        );

        // Provider ids were seeded for the show and the episode.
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

        // The run finalized with item counters untouched (D7).
        let stored = library::find_by_id(&pool, created.library.id)
            .await
            .expect("find");
        assert_eq!(stored.enrichment_status, PipelineStatus::Done);
        assert_eq!(stored.enrichment_done, 0);
        assert_eq!(stored.enrichment_total, 0);
    }
}
