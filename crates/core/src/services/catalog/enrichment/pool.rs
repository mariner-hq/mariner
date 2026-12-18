//! Enrichment pool.

use super::*;

/// Background worker pool for metadata enrichment: tasks arrive via
/// [`enqueue`](EnrichmentWorkerPool::enqueue), progress leaves as SSE events, workers exit on drop.
#[derive(Clone)]
pub struct EnrichmentWorkerPool {
    pub(super) tx: mpsc::Sender<EnrichmentTask>,
    /// Worker count recorded at spawn — `0` means "no workers, never busy".
    pub(super) max_concurrent: usize,
    pub(super) counters: Arc<Mutex<HashMap<LibraryId, Arc<EnrichmentCounters>>>>,
    /// Serializes the "is a run active?" check + counter reset + first enqueue,
    /// so two concurrent admin triggers cannot clobber each other's accounting.
    pub(super) start_locks: Arc<Mutex<HashMap<LibraryId, Arc<tokio::sync::Mutex<()>>>>>,
}

/// Shared completion write, called after every item/show task and in both panic
/// arms so a run cannot stick at 'running' with no workers. Single-winner: only
/// the worker that flips `run_active` proceeds, and the `WHERE` guard makes the
/// write idempotent against a residual race.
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
    if c.pending_tasks.load(Ordering::Relaxed) != 0 {
        return;
    }
    if c.run_active
        .compare_exchange(true, false, Ordering::Relaxed, Ordering::Relaxed)
        .is_err()
    {
        return;
    }
    let status = if c.cancel_requested.load(Ordering::Relaxed) {
        "cancelled"
    } else {
        "done"
    };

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
                SqlValue::text(status),
                SqlValue::integer(c.total_processed.load(Ordering::Relaxed) as i64),
                SqlValue::integer(c.enqueued_total.load(Ordering::Relaxed) as i64),
                SqlValue::integer(c.failed.load(Ordering::Relaxed) as i64),
                SqlValue::integer(c.episodes_written.load(Ordering::Relaxed) as i64),
            ],
            // Defense-in-depth: finalize only the run whose total this row still records.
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

    // Terminal SSE tick: after the 'done' write lands, publish ONE event with
    // `run_complete = true`. A show-first run reports `done=0/total=0` on every
    // tick, so otherwise the UI treats the run as active forever.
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

/// Decrement the in-flight show counter (floored at 0) after every show task.
/// `enqueue` increments it before the send loop, so the decrement cannot precede it.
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
    /// Enqueue a batch without blocking. Item tasks are stamped with the pool's
    /// scan generation so workers discard stale ones; show tasks are never gated.
    ///
    /// Only items feed the item progress counters (shows are counted in
    /// `pending_shows`). Returns `Err` when all workers have exited; the bounded
    /// channel (`4× max_concurrent`) backpressures the scan orchestrator.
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
        c.pending_tasks.fetch_add(count, Ordering::Relaxed);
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

    /// Begin a tracked run: reset the counters and mark the run active. **Owns
    /// the reset** — callers must not also call [`reset_counters`](Self::reset_counters).
    pub fn note_run_started(&self, library_id: &LibraryId) {
        let c = enrichment_counters_for(&self.counters, library_id);
        c.reset();
        c.run_active.store(true, Ordering::Relaxed);
    }

    /// Abort a started-but-not-enqueued run so the library is not left busy.
    /// Callers must hold the per-library [`run_start_lock`](Self::run_start_lock).
    pub fn note_run_aborted(&self, library_id: &LibraryId) {
        let c = enrichment_counters_for(&self.counters, library_id);
        c.run_active.store(false, Ordering::Relaxed);
    }

    /// Stop the active run: queued tasks are skipped (not executed) by workers,
    /// in-flight tasks finish, and the run finalizes as `cancelled`.
    pub fn cancel_run(&self, library_id: &LibraryId) {
        let c = enrichment_counters_for(&self.counters, library_id);
        c.cancel_requested.store(true, Ordering::Relaxed);
    }

    /// Handed out per library so concurrent run-start sequences contend on one lock.
    pub fn run_start_lock(&self, library_id: &LibraryId) -> Arc<tokio::sync::Mutex<()>> {
        let mut map = self.start_locks.lock().unwrap_or_else(|e| e.into_inner());
        map.entry(library_id.clone())
            .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
            .clone()
    }

    /// Keeps the persisted `running` total aligned with the in-memory counter so
    /// [`maybe_finalize`]'s guard matches.
    pub fn enqueued_total(&self, library_id: &LibraryId) -> u64 {
        enrichment_counters_for(&self.counters, library_id)
            .enqueued_total
            .load(Ordering::Relaxed)
    }

    /// Still-in-flight show tasks — the only progress signal for a show-first run.
    pub fn pending_shows(&self, library_id: &LibraryId) -> u64 {
        enrichment_counters_for(&self.counters, library_id)
            .pending_shows
            .load(Ordering::Relaxed)
    }

    pub fn note_show_finished(&self, library_id: &LibraryId) {
        note_show_finished_for(&self.counters, library_id);
    }

    /// The busy gate that rejects re-scans — true only while a tracked run is active.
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

    /// A `max_concurrent = 0` pool never processes tasks, so never stamp 'running'.
    pub fn has_workers(&self) -> bool {
        self.max_concurrent > 0
    }

    /// Reset counters and bump the scan generation. Prefer
    /// [`note_run_started`](Self::note_run_started), which also marks the run active.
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
