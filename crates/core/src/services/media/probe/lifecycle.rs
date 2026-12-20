//! Probe run lifecycle: counters, guards and terminal finalization.

use super::ProbeService;
use crate::LibraryId;
use crate::events::{EventBus, ProbeBatchProgress};
use mariner_db::write_actor::{SqlValue, TableName, WriteActorHandle, WriteCommand};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::oneshot;

/// Lifecycle of one tracked scan-probe run.
///
/// Invariants:
/// - `Idle -> Feeding` on `note_run_started` (reset). `Feeding -> Sealed` on
///   `seal_run`, either explicitly or from the run guard's `Drop`.
/// - `Sealed -> Finalizing` happens only when `pending_jobs == 0`, chosen by a
///   single finalizer under the phase lock. `Finalizing` owns the terminal DB
///   write and terminal progress event.
/// - `Finalizing -> Idle` on a confirmed write and event. A write failure moves
///   `Finalizing -> Sealed` and leaves the run active with no terminal event so
///   a later cancel or restart recovery can retry it. An abandoned finalizer
///   (dropped or panicking future) moves `Finalizing -> Idle` from its guard.
/// - `pending_jobs` counts every reserved tracked job until completion, failure,
///   cancellation or rollback. Reservations happen only in `Feeding`; phase
///   transitions and reservations share the phase mutex.
/// - `generation` advances on every reset; tracked jobs only touch counters of
///   their own generation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RunPhase {
    Idle,
    Feeding,
    Sealed,
    Finalizing,
}

pub(super) struct ProbeCounters {
    pub(super) total_processed: AtomicU64,
    pub(super) enqueued_total: AtomicU64,
    pub(super) probed: AtomicU64,
    pub(super) already_fresh: AtomicU64,
    pub(super) failed: AtomicU64,
    pub(super) generation: AtomicU64,
    /// Accepted tracked jobs not yet completed, failed, cancelled or rolled back.
    pub(super) pending_jobs: AtomicU64,
    /// Serializes phase transitions with tracked enqueue reservations.
    pub(super) phase: Mutex<RunPhase>,
    /// Set by cancellation: queued scan jobs are cancelled and the run finalizes `cancelled`.
    pub(super) cancel_requested: AtomicBool,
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
            pending_jobs: AtomicU64::new(0),
            phase: Mutex::new(RunPhase::Idle),
            cancel_requested: AtomicBool::new(false),
        }
    }
}

impl ProbeCounters {
    pub(super) fn reset(&self) {
        self.reset_state(RunPhase::Idle);
    }

    pub(super) fn reset_for_run(&self) {
        self.reset_state(RunPhase::Feeding);
    }

    fn reset_state(&self, start_phase: RunPhase) {
        let mut phase = self.phase.lock().unwrap_or_else(|e| e.into_inner());
        self.total_processed.store(0, Ordering::Release);
        self.enqueued_total.store(0, Ordering::Release);
        self.probed.store(0, Ordering::Release);
        self.already_fresh.store(0, Ordering::Release);
        self.failed.store(0, Ordering::Release);
        self.pending_jobs.store(0, Ordering::Release);
        self.cancel_requested.store(false, Ordering::Release);
        self.generation.fetch_add(1, Ordering::AcqRel);
        *phase = start_phase;
    }

    pub(super) fn is_active(&self) -> bool {
        !matches!(
            *self.phase.lock().unwrap_or_else(|e| e.into_inner()),
            RunPhase::Idle
        )
    }
}

pub(super) fn probe_counters_for(
    map: &Mutex<HashMap<LibraryId, Arc<ProbeCounters>>>,
    id: &LibraryId,
) -> Arc<ProbeCounters> {
    let mut m = map.lock().unwrap_or_else(|e| e.into_inner());
    m.entry(id.clone())
        .or_insert_with(|| Arc::new(ProbeCounters::default()))
        .clone()
}

/// Clears the single-winner finalization state if the finalizer is dropped or
/// panics before reaching an explicit transition.
struct FinalizeGuard {
    counters: Arc<ProbeCounters>,
    generation: u64,
    armed: bool,
}

impl FinalizeGuard {
    fn finish(mut self, phase: RunPhase) {
        self.armed = false;
        let mut current = self
            .counters
            .phase
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if self.counters.generation.load(Ordering::Acquire) == self.generation
            && *current == RunPhase::Finalizing
        {
            *current = phase;
        }
    }
}

impl Drop for FinalizeGuard {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let mut current = self
            .counters
            .phase
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if self.counters.generation.load(Ordering::Acquire) == self.generation
            && *current == RunPhase::Finalizing
        {
            *current = RunPhase::Idle;
            tracing::warn!("probe finalization abandoned; clearing active run state");
        }
    }
}

/// Account for one finished or cancelled job and finalize once none remain.
async fn finish_probe_job(
    counters: &Arc<Mutex<HashMap<LibraryId, Arc<ProbeCounters>>>>,
    lid: &LibraryId,
    write_actor: &WriteActorHandle,
    events: Option<&EventBus>,
) {
    let c = probe_counters_for(counters, lid);
    let _ = c
        .pending_jobs
        .try_update(Ordering::Release, Ordering::Relaxed, |v| {
            Some(v.saturating_sub(1))
        });
    probe_maybe_finalize(counters, lid, write_actor, events).await;
}

async fn write_terminal_probe_status(
    write_actor: &WriteActorHandle,
    lid: &LibraryId,
    status: &str,
    done: u64,
    total: u64,
    failed: u64,
) -> Result<(), String> {
    let (tx, rx) = oneshot::channel();
    write_actor
        .send_low(WriteCommand::GenericUpdate {
            table: TableName::Libraries,
            set_columns: vec!["probe_status", "probe_done", "probe_total", "probe_failed"],
            set_values: vec![
                SqlValue::text(status),
                SqlValue::integer(done as i64),
                SqlValue::integer(total as i64),
                SqlValue::integer(failed as i64),
            ],
            filter_columns: vec!["id", "probe_status"],
            filter_values: vec![SqlValue::text(lid.as_str()), SqlValue::text("running")],
            reply: tx,
        })
        .await
        .map_err(|e| format!("write send failed: {e}"))?;
    match rx.await {
        Ok(Ok(rows)) if rows > 0 => Ok(()),
        Ok(Ok(_)) => Err("write matched no running library row".to_owned()),
        Ok(Err(e)) => Err(format!("write failed: {e}")),
        Err(_) => Err("write reply dropped".to_owned()),
    }
}

/// Completion write for a probe run — the probe analog of enrichment's
/// `maybe_finalize`. Called after every task, from cancellation and after the
/// enqueue seal so a run never sticks at 'running'. Finalization waits for the
/// seal and for `pending_jobs == 0`; the single-winner guard stays active until
/// the terminal write and terminal progress event complete, and the
/// `probe_status='running'` guard keeps the write idempotent. A failed write
/// publishes no terminal event and leaves the run active for retry/recovery.
pub(super) async fn probe_maybe_finalize(
    counters: &Arc<Mutex<HashMap<LibraryId, Arc<ProbeCounters>>>>,
    lid: &LibraryId,
    write_actor: &WriteActorHandle,
    events: Option<&EventBus>,
) {
    let c = probe_counters_for(counters, lid);
    let (status, generation) = {
        let mut phase = c.phase.lock().unwrap_or_else(|e| e.into_inner());
        match *phase {
            RunPhase::Idle | RunPhase::Feeding | RunPhase::Finalizing => return,
            RunPhase::Sealed => {
                if c.pending_jobs.load(Ordering::Acquire) != 0 {
                    return;
                }
                *phase = RunPhase::Finalizing;
                let status = if c.cancel_requested.load(Ordering::Acquire) {
                    "cancelled"
                } else {
                    "done"
                };
                (status, c.generation.load(Ordering::Acquire))
            }
        }
    };
    let guard = FinalizeGuard {
        counters: Arc::clone(&c),
        generation,
        armed: true,
    };

    let done = c.total_processed.load(Ordering::Acquire);
    let total = c.enqueued_total.load(Ordering::Acquire);
    let failed = c.failed.load(Ordering::Acquire);
    let probed = c.probed.load(Ordering::Acquire);
    let already_fresh = c.already_fresh.load(Ordering::Acquire);

    if let Err(error) =
        write_terminal_probe_status(write_actor, lid, status, done, total, failed).await
    {
        tracing::error!(
            library_id = %lid,
            error = %error,
            "probe completion status write failed; leaving run active"
        );
        guard.finish(RunPhase::Sealed);
        return;
    }

    // Publish the terminal tick only after the authoritative write has landed,
    // so the SSE-driven invalidation refetches the terminal status.
    if let Some(bus) = events {
        bus.publish(&ProbeBatchProgress {
            library_id: lid.clone(),
            done,
            total,
            probed,
            already_fresh,
            failed,
            run_complete: true,
        })
        .await;
    }

    guard.finish(RunPhase::Idle);
}

/// Guard owning the lifetime of a tracked scan-probe run.
///
/// Call [`seal`](Self::seal) after the enqueue loop and cancel check. Dropping
/// an unsealed guard still spawns the seal, so a panic, early return or dropped
/// pipeline future cannot leave the run feeding forever.
#[must_use = "a probe run guard must be sealed; dropping it seals asynchronously"]
pub struct ProbeRunGuard {
    probe: ProbeService,
    library_id: LibraryId,
    sealed: bool,
}

impl ProbeRunGuard {
    pub(super) fn new(probe: ProbeService, library_id: LibraryId) -> Self {
        Self {
            probe,
            library_id,
            sealed: false,
        }
    }

    /// Seal the run and await its terminal write when no accepted work remains.
    pub async fn seal(mut self) {
        self.sealed = true;
        self.probe.seal_run(&self.library_id).await;
    }
}

impl Drop for ProbeRunGuard {
    fn drop(&mut self) {
        if self.sealed {
            return;
        }
        let probe = self.probe.clone();
        let library_id = self.library_id.clone();
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                probe.seal_run(&library_id).await;
            });
        } else {
            tracing::error!(
                library_id = %self.library_id,
                "probe run guard dropped without a runtime; run was not sealed"
            );
        }
    }
}

/// Owns the bulk scan job's `pending_jobs` reservation for the lifetime of one
/// `probe_scan` handler. Normal completion calls [`finish`](Self::finish); a
/// cancelled, timed-out or panicking handler drops the guard, which releases
/// the reservation and spawns finalization so the run cannot stick at
/// `running` when the queue abandons the handler future.
pub(super) struct ProbeScanReservationGuard {
    probe: ProbeService,
    counters: Arc<ProbeCounters>,
    library_id: LibraryId,
    generation: u64,
    armed: bool,
}

impl ProbeScanReservationGuard {
    pub(super) fn new(
        probe: &ProbeService,
        counters: Arc<ProbeCounters>,
        library_id: LibraryId,
        generation: u64,
    ) -> Self {
        Self {
            probe: probe.clone(),
            counters,
            library_id,
            generation,
            armed: true,
        }
    }

    fn owns_current_generation(&self) -> bool {
        self.counters.generation.load(Ordering::Acquire) == self.generation
    }

    fn release_reservation(&self) {
        let _ = self
            .counters
            .pending_jobs
            .try_update(Ordering::Release, Ordering::Relaxed, |v| {
                Some(v.saturating_sub(1))
            });
    }

    /// Release the reservation and finalize. `cancelled` records an operator
    /// cancellation or an error/abandoned handler before the terminal write.
    pub(super) async fn finish(mut self, cancelled: bool) {
        self.armed = false;
        if !self.owns_current_generation() {
            return;
        }
        if cancelled {
            self.counters
                .cancel_requested
                .store(true, Ordering::Release);
        }
        self.release_reservation();
        probe_maybe_finalize(
            &self.probe.counters,
            &self.library_id,
            &self.probe.write_actor,
            self.probe.events.as_ref(),
        )
        .await;
    }
}

impl Drop for ProbeScanReservationGuard {
    fn drop(&mut self) {
        if !self.armed || !self.owns_current_generation() {
            return;
        }
        self.counters
            .cancel_requested
            .store(true, Ordering::Release);
        self.release_reservation();
        let probe = self.probe.clone();
        let library_id = self.library_id.clone();
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                probe_maybe_finalize(
                    &probe.counters,
                    &library_id,
                    &probe.write_actor,
                    probe.events.as_ref(),
                )
                .await;
            });
        } else {
            tracing::warn!(
                library_id = %self.library_id,
                "probe scan job dropped without a runtime; finalization deferred"
            );
        }
    }
}

/// Releases a tracked job's reservation on every exit path, including early
/// errors and panics that never reach the normal completion path.
pub(super) struct TrackedJobGuard {
    probe: ProbeService,
    counters: Arc<ProbeCounters>,
    library_id: LibraryId,
    generation: u64,
    armed: bool,
    /// True once the job outcome counters were recorded, so a later drop only
    /// releases the reservation instead of double-counting a failure.
    accounted: bool,
}

impl TrackedJobGuard {
    pub(super) fn new(
        probe: &ProbeService,
        counters: Arc<ProbeCounters>,
        library_id: LibraryId,
        generation: u64,
    ) -> Self {
        Self {
            probe: probe.clone(),
            counters,
            library_id,
            generation,
            armed: true,
            accounted: false,
        }
    }

    /// Mark outcome counters as recorded before awaiting non-accounting work.
    pub(super) fn mark_accounted(&mut self) {
        self.accounted = true;
    }

    pub(super) async fn finish(mut self) {
        self.armed = false;
        finish_probe_job(
            &self.probe.counters,
            &self.library_id,
            &self.probe.write_actor,
            self.probe.events.as_ref(),
        )
        .await;
    }
}

impl Drop for TrackedJobGuard {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        if self.counters.generation.load(Ordering::Acquire) != self.generation {
            // A newer scan reset the counters; this stale job owns nothing here.
            return;
        }
        if !self.accounted {
            // An early-exit job is a processed failure: keep done/total aligned.
            self.counters.failed.fetch_add(1, Ordering::Release);
            self.counters
                .total_processed
                .fetch_add(1, Ordering::Release);
        }
        let _ = self
            .counters
            .pending_jobs
            .try_update(Ordering::Release, Ordering::Relaxed, |v| {
                Some(v.saturating_sub(1))
            });
        let probe = self.probe.clone();
        let library_id = self.library_id.clone();
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                probe_maybe_finalize(
                    &probe.counters,
                    &library_id,
                    &probe.write_actor,
                    probe.events.as_ref(),
                )
                .await;
            });
        } else {
            tracing::warn!(
                library_id = %self.library_id,
                "tracked probe job dropped without a runtime; finalization deferred"
            );
        }
    }
}
