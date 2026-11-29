//! Enrichment pool.

use super::*;

/// Background worker pool for metadata enrichment.
///
/// Accepts tasks via [`enqueue`](EnrichmentWorkerPool::enqueue) and processes
/// each item's metadata (provider search + fetch + DB write). Publishes
/// [`BulkEnrichmentProgress`] events for SSE. Workers exit when the pool is
/// dropped.
#[derive(Clone)]
pub struct EnrichmentWorkerPool {
    pub(super) tx: mpsc::Sender<EnrichmentTask>,
    /// Worker count recorded at spawn — `0` means "no workers, never busy"
    /// (the service can be configured with `max_concurrent = 0`).
    pub(super) max_concurrent: usize,
    pub(super) counters: Arc<Mutex<HashMap<LibraryId, Arc<EnrichmentCounters>>>>,
    /// Per-library start locks: serialize the "is a run active?" check + counter
    /// reset + first enqueue so two concurrent admin triggers on the same
    /// library can't clobber each other's run accounting.
    pub(super) start_locks: Arc<Mutex<HashMap<LibraryId, Arc<tokio::sync::Mutex<()>>>>>,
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
pub(super) async fn maybe_finalize(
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
    let _ = write_actor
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
        })
        .await;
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
pub(super) fn note_show_finished_for(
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
    /// saturated, `send.await` applies backpressure to the enqueuer (the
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
        let generation = c.generation.load(Ordering::Relaxed);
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
                    generation,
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
    /// `active`-check → counter reset → first enqueue). Returns the same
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

/// An owner whose artwork the enrichment prefetch warms.
#[derive(Clone)]
pub(super) enum ImagePrefetchOwner {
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
