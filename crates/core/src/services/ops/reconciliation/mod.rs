//! Crash-only startup reconciliation (R2).
//!
//! A process that was `SIGKILL`ed (or lost power) leaves three kinds of
//! garbage behind: database rows that describe work nobody is running,
//! on-disk artifacts that no process owns any more, and — on Unix — the
//! ffmpeg children that outlived their parent. This module runs **before the
//! server serves a single request** and reclaims all three, then emits one
//! structured [`StartupReport`].
//!
//! # What is reconciled
//!
//! - **Database:** `PRAGMA quick_check` still gates the boot, and the WAL is
//!   checkpointed so the next boot starts from a compact file. Both outcomes
//!   land in [`DatabaseReport`].
//! - **Scan pipeline status:** [`crate::services::LibraryService`] resets
//!   crash-leftover `running` statuses (the existing boot step); its affected
//!   row count is carried in the report.
//! - **Job queue:** [`crate::services::QueueService::start`] re-queues or
//!   fails every row a dead process left `running`; [`QueueRecoveryReport`]
//!   is carried in the report.
//! - **HLS session dirs:** a directory under `hls.cache_dir` whose name is a
//!   UUID is an app-minted session. At boot no session can be live in this
//!   process, so a directory untouched for the grace window is removed —
//!   unless an attributable ffmpeg still references it (then it is stopped
//!   first) or an **unattributable** process does (then it is protected).
//! - **Remux cache:** a `.mp4` without a `.done` marker is an interrupted
//!   remux (the job's partial). It is removed once past the partial grace.
//!   Completed files and their `.done` markers follow the cache TTL, and
//!   `.failed` tombstones follow the retry cadence — exactly the policies
//!   [`crate::services::RemuxService::cleanup_expired`] uses at runtime.
//! - **App-owned temp files:** download `{id}.part.{ext}` temporaries and
//!   image `{id}.tmp{pid}` writes are removed past the same grace.
//! - **Ephemeral registries:** the HLS session map, the remux in-flight map
//!   and the party-room registry are cleared explicitly (all are per-process
//!   state, so no entry can outlive a restart).
//! - **Orphan ffmpeg:** a Linux `/proc` scan attributes a process to us only
//!   when its executable is `ffmpeg` **and** its last argument (the output
//!   path, the shape every spawn site builds) points into a session / remux
//!   path this server minted. Such a process is stopped with `SIGTERM`, then
//!   a bounded `SIGKILL`. Anything else is left alone: there is no blind
//!   `pkill ffmpeg`, and an `ffmpeg` that merely *reads* a cached file (the
//!   path is an input, not the last argument) protects that path instead.
//!
//! # Safety bounds
//!
//! - Deletion is path-contained: only direct `UUID`-named children of a
//!   canonicalised cache root are considered, symlinks are never followed,
//!   and the root itself is never removed.
//! - Every sweep is capped at [`MAX_SWEEP_ENTRIES`]; a larger tree is
//!   reported as `truncated` and left for the periodic cleanup jobs.
//! - Errors are collected, capped at [`MAX_REPORTED_ERRORS`], and never abort
//!   the boot — a cache that cannot be cleaned is not a reason to refuse to
//!   serve.
//! - A directory or file referenced by a process we cannot attribute is
//!   **kept**, not deleted.
//!
//! # Known gap
//!
//! The server does not write an app-owned pid/session marker next to each
//! child (R1 reaps children on a graceful shutdown, so markers are only
//! relevant after a hard kill). Attribution therefore relies on the
//! app-minted session directory / remux target appearing as the last argument
//! in `/proc/<pid>/cmdline`.
//! A process whose argv hides that path, or a second Mariner instance sharing
//! the same cache roots (unsupported — each instance must own its caches),
//! cannot be attributed. On non-Linux platforms `/proc` is unavailable and the
//! process scan reports `supported = false`; filesystem reconciliation still
//! runs. Docker's `init: true` reaps orphaned descendants, which covers the
//! container deployment path.

use crate::services::{HlsService, PartyRegistry, QueueRecoveryReport, RemuxService};
use mariner_db::maintenance::{checkpoint_wal, quick_check};
use mariner_db::models::error::ModelError;
use serde::Serialize;
use sqlx::SqlitePool;
use std::path::PathBuf;
use std::time::Duration;

mod filesystem;
mod processes;
#[cfg(test)]
mod tests;

use filesystem::{scan_hls, scan_remux, sweep_hls, sweep_remux, sweep_temp};
use processes::reconcile_orphan_processes;

// ---------------------------------------------------------------------------
// Public bounds
// ---------------------------------------------------------------------------

/// Maximum directory entries one sweep may inspect.
///
/// A cache larger than this is pathological (the periodic cleanup jobs keep it
/// bounded in normal operation). The cap makes boot-time I/O finite; the rest
/// is reported as `truncated` and handled by the scheduled passes.
pub const MAX_SWEEP_ENTRIES: usize = 10_000;

/// Maximum error strings kept in the report. The full count is always kept;
/// the vector is capped so a broken mount cannot produce an unbounded log.
pub const MAX_REPORTED_ERRORS: usize = 20;

/// Default grace for a partial remux or an app temporary file.
///
/// Any file older than this cannot belong to a live job in this process
/// (nothing is running yet) and is long past ffmpeg's open/write window.
pub const DEFAULT_STALE_PARTIAL_GRACE: Duration = Duration::from_secs(300);

/// How long an attributable orphan gets to honour `SIGTERM`.
pub const ORPHAN_TERM_GRACE: Duration = Duration::from_secs(2);

/// How long the kernel gets to reap an orphan after `SIGKILL`.
pub const ORPHAN_KILL_GRACE: Duration = Duration::from_secs(1);

// ---------------------------------------------------------------------------
// Report
// ---------------------------------------------------------------------------

/// Outcome of the boot integrity gate + WAL checkpoint.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct DatabaseReport {
    /// `PRAGMA quick_check` returned `ok`.
    pub quick_check: bool,
    /// `PRAGMA wal_checkpoint(TRUNCATE)` succeeded.
    pub wal_checkpoint: bool,
}

/// HLS session-directory sweep counts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct HlsSweepReport {
    /// Stale session directories removed.
    pub session_dirs_removed: u64,
    /// Directories kept because they are inside the grace window or held by
    /// a process that could not be attributed.
    pub live_dirs_kept: u64,
    /// Entries ignored because they are not app-minted `UUID` directories.
    pub foreign_entries_skipped: u64,
    /// Directory entries inspected.
    pub scanned: u64,
}

/// Remux-cache sweep counts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct RemuxSweepReport {
    /// Partial `.mp4` files without a `.done` marker removed.
    pub partials_removed: u64,
    /// `.failed` tombstones (and their unusable partial) removed past the
    /// retry cadence.
    pub tombstones_removed: u64,
    /// Completed files (plus their `.done` marker) removed past the TTL.
    pub completed_removed: u64,
    /// Orphan markers whose target file was already gone.
    pub orphan_markers_removed: u64,
    /// Per-item directories removed because the sweep emptied them.
    pub empty_item_dirs_removed: u64,
    /// Files kept because they are fresh or held by an unattributable
    /// process.
    pub live_files_kept: u64,
    /// Entries ignored because they are not app-minted cache shapes.
    pub foreign_entries_skipped: u64,
}

/// App-owned temporary-file sweep counts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct TempSweepReport {
    /// Temporary files removed.
    pub files_removed: u64,
    /// Temporary files kept because they are fresh.
    pub live_files_kept: u64,
    /// Entries inspected.
    pub scanned: u64,
}

/// Orphan-process reconciliation counts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct OrphanProcessReport {
    /// Whether the platform supports process attribution (`/proc`).
    pub supported: bool,
    /// Attributable ffmpeg processes found.
    pub detected: u64,
    /// Attributable processes stopped (exit observed inside the bounds).
    pub terminated: u64,
    /// Attributable processes that did not exit inside the bounds; their
    /// paths stay protected.
    pub unresponsive: u64,
    /// Processes referencing an app path but not attributable (not an ffmpeg
    /// executable); their paths stay protected.
    pub unattributable_references: u64,
}

/// Everything one startup reconciliation pass did.
///
/// Logged by [`StartupReport::log`] and returned by
/// [`StartupReconciler::run`] so tests can assert the safe set exactly.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct StartupReport {
    /// Database integrity + WAL checkpoint outcome.
    pub database: DatabaseReport,
    /// Library pipeline rows reset from crash-leftover `running` to `idle`.
    pub pipeline_rows_reset: u64,
    /// Job rows recovered from a previous process's interrupted run.
    pub queue: QueueRecoveryReport,
    /// Ephemeral registry entries dropped.
    pub hls_sessions_cleared: usize,
    /// Ephemeral remux in-flight entries dropped.
    pub remux_in_flight_cleared: usize,
    /// Ephemeral party rooms dropped.
    pub party_rooms_cleared: usize,
    /// HLS session-directory sweep.
    pub hls: HlsSweepReport,
    /// Remux cache sweep.
    pub remux: RemuxSweepReport,
    /// App temporary-file sweep.
    pub temp: TempSweepReport,
    /// Orphan-process reconciliation.
    pub orphan_processes: OrphanProcessReport,
    /// A bound stopped a sweep before the whole tree was inspected.
    pub truncated: bool,
    /// Total errors observed (the `errors` vector is capped).
    pub error_count: u64,
    /// The first [`MAX_REPORTED_ERRORS`] error messages.
    pub errors: Vec<String>,
}

impl StartupReport {
    fn record_error(&mut self, context: &str, error: &dyn std::fmt::Display) {
        self.error_count += 1;
        if self.errors.len() < MAX_REPORTED_ERRORS {
            self.errors.push(format!("{context}: {error}"));
        }
    }

    /// Emit the report as one structured log event plus the capped error list.
    pub fn log(&self) {
        tracing::info!(
            target: "mariner::startup",
            quick_check = self.database.quick_check,
            wal_checkpoint = self.database.wal_checkpoint,
            pipeline_rows_reset = self.pipeline_rows_reset,
            queue_requeued = self.queue.requeued,
            queue_failed = self.queue.failed,
            queue_cancelled = self.queue.cancelled,
            hls_sessions_cleared = self.hls_sessions_cleared,
            remux_in_flight_cleared = self.remux_in_flight_cleared,
            party_rooms_cleared = self.party_rooms_cleared,
            hls_dirs_removed = self.hls.session_dirs_removed,
            hls_dirs_kept = self.hls.live_dirs_kept,
            remux_partials_removed = self.remux.partials_removed,
            remux_tombstones_removed = self.remux.tombstones_removed,
            remux_completed_removed = self.remux.completed_removed,
            temp_files_removed = self.temp.files_removed,
            orphans_supported = self.orphan_processes.supported,
            orphans_detected = self.orphan_processes.detected,
            orphans_terminated = self.orphan_processes.terminated,
            orphans_unresponsive = self.orphan_processes.unresponsive,
            orphans_unattributable = self.orphan_processes.unattributable_references,
            truncated = self.truncated,
            errors = self.error_count,
            "startup reconciliation complete"
        );
        for error in &self.errors {
            tracing::warn!(target: "mariner::startup", error, "startup reconciliation error");
        }
    }
}

// ---------------------------------------------------------------------------
// Database gate
// ---------------------------------------------------------------------------

/// Boot gate: verify SQLite integrity, then checkpoint + truncate the WAL.
///
/// `quick_check` must keep gating the boot (a corrupt database is not a
/// servable state). The checkpoint is what reclaims the WAL frames a crash
/// left behind and keeps the next start's WAL compact.
pub async fn reconcile_database(pool: &SqlitePool) -> Result<DatabaseReport, ModelError> {
    quick_check(pool).await?;
    // A checkpoint failure is not a corrupt database: report it (the periodic
    // maintenance pass retries) instead of refusing to serve.
    let wal_checkpoint = match checkpoint_wal(pool).await {
        Ok(()) => true,
        Err(error) => {
            tracing::warn!(%error, "startup WAL checkpoint failed");
            false
        }
    };
    Ok(DatabaseReport {
        quick_check: true,
        wal_checkpoint,
    })
}

// ---------------------------------------------------------------------------
// Sweep specifications
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct HlsSweep {
    root: PathBuf,
    grace: Duration,
}

#[derive(Debug, Clone)]
struct RemuxSweep {
    root: PathBuf,
    ttl: Duration,
    retry_after: Duration,
    partial_grace: Duration,
}

#[derive(Debug, Clone, Copy)]
enum TempShape {
    /// `{download-id}.part.{mp4,webm,mkv}` directly under the cache root.
    DownloadPart,
    /// `{image-id}.tmp{pid}`, up to `{root}/{subject}/{kind}/`.
    ImageTmp,
}

#[derive(Debug, Clone)]
struct TempSweep {
    root: PathBuf,
    shape: TempShape,
    grace: Duration,
}

/// Crash-only startup reconciliation. Build it from the boot configuration,
/// attach the live services whose ephemeral registries must be reset, then
/// call [`Self::run`] once — before the router starts serving.
#[derive(Clone)]
pub struct StartupReconciler {
    hls: Option<HlsSweep>,
    remux: Option<RemuxSweep>,
    temp: Vec<TempSweep>,
    hls_service: Option<HlsService>,
    remux_service: Option<RemuxService>,
    party_registry: Option<PartyRegistry>,
    database: DatabaseReport,
    pipeline_rows_reset: u64,
    queue: QueueRecoveryReport,
    max_entries: usize,
}

impl Default for StartupReconciler {
    fn default() -> Self {
        Self {
            hls: None,
            remux: None,
            temp: Vec::new(),
            hls_service: None,
            remux_service: None,
            party_registry: None,
            database: DatabaseReport::default(),
            pipeline_rows_reset: 0,
            queue: QueueRecoveryReport::default(),
            max_entries: MAX_SWEEP_ENTRIES,
        }
    }
}

impl StartupReconciler {
    /// An empty reconciler (no cache roots, no registries). Builders add the
    /// scopes this deployment actually uses.
    pub fn new() -> Self {
        Self::default()
    }

    /// Reconcile stale HLS session directories under `root`, removing only
    /// those untouched for `grace`.
    pub fn with_hls_cache(mut self, root: PathBuf, grace: Duration) -> Self {
        self.hls = Some(HlsSweep { root, grace });
        self
    }

    /// Reconcile the remux cache under `root` with the runtime TTL / retry
    /// policy and a startup grace for partials.
    pub fn with_remux_cache(
        mut self,
        root: PathBuf,
        ttl: Duration,
        retry_after: Duration,
        partial_grace: Duration,
    ) -> Self {
        self.remux = Some(RemuxSweep {
            root,
            ttl,
            retry_after,
            partial_grace,
        });
        self
    }

    /// Sweep download `.part.{ext}` temporaries under `root`.
    pub fn with_download_cache(mut self, root: PathBuf, grace: Duration) -> Self {
        self.temp.push(TempSweep {
            root,
            shape: TempShape::DownloadPart,
            grace,
        });
        self
    }

    /// Sweep image-cache `*.tmp{pid}` writes under `root`.
    pub fn with_image_cache(mut self, root: PathBuf, grace: Duration) -> Self {
        self.temp.push(TempSweep {
            root,
            shape: TempShape::ImageTmp,
            grace,
        });
        self
    }

    /// Clear this HLS service's ephemeral registry and report its size.
    pub fn with_hls_service(mut self, service: HlsService) -> Self {
        self.hls_service = Some(service);
        self
    }

    /// Clear this remux service's in-flight map and report its size.
    pub fn with_remux_service(mut self, service: RemuxService) -> Self {
        self.remux_service = Some(service);
        self
    }

    /// Clear the shared party-room registry and report its size.
    pub fn with_party_registry(mut self, registry: PartyRegistry) -> Self {
        self.party_registry = Some(registry);
        self
    }

    /// Record the completed database gate so the single report carries it.
    pub fn with_database(mut self, report: DatabaseReport) -> Self {
        self.database = report;
        self
    }

    /// Record the library pipeline-status row count reset at boot.
    pub fn with_pipeline_rows_reset(mut self, rows: u64) -> Self {
        self.pipeline_rows_reset = rows;
        self
    }

    /// Record the job-queue boot recovery outcome.
    pub fn with_queue_recovery(mut self, report: QueueRecoveryReport) -> Self {
        self.queue = report;
        self
    }

    /// Override the per-sweep entry bound (tests use a small value).
    pub fn with_max_entries(mut self, max_entries: usize) -> Self {
        self.max_entries = max_entries.max(1);
        self
    }

    /// Run every configured phase and return the one report.
    ///
    /// Phases run in a fixed order: registries first (so no in-memory entry
    /// can describe a dir the sweep is about to remove), then the process scan
    /// and the filesystem sweeps. Database and queue outcomes were recorded by
    /// the boot gate before this call; the caller logs the returned report.
    pub async fn run(&self) -> StartupReport {
        let mut report = StartupReport {
            database: self.database,
            pipeline_rows_reset: self.pipeline_rows_reset,
            queue: self.queue,
            ..StartupReport::default()
        };

        if let Some(service) = &self.hls_service {
            report.hls_sessions_cleared = service.reset_ephemeral_registry().await;
        }
        if let Some(service) = &self.remux_service {
            report.remux_in_flight_cleared = service.reset_ephemeral_registry().await;
        }
        if let Some(registry) = &self.party_registry {
            report.party_rooms_cleared = registry.clear().await;
        }

        // Collect the app-minted paths a stale ffmpeg could still reference,
        // stop the ones we can attribute, and learn which paths another,
        // unattributable process holds.
        let mut candidate_dirs: Vec<PathBuf> = Vec::new();
        let mut candidate_files: Vec<PathBuf> = Vec::new();
        let hls_scan = match &self.hls {
            Some(spec) => Some(scan_hls(spec, self.max_entries, &mut report).await),
            None => None,
        };
        if let Some(scan) = &hls_scan {
            candidate_dirs.extend(scan.dirs.iter().cloned());
        }
        let remux_scan = match &self.remux {
            Some(spec) => Some(scan_remux(spec, self.max_entries, &mut report).await),
            None => None,
        };
        if let Some(scan) = &remux_scan {
            candidate_files.extend(
                scan.items
                    .iter()
                    .flat_map(|item| item.files.iter().cloned()),
            );
        }
        let protected =
            reconcile_orphan_processes(&candidate_dirs, &candidate_files, &mut report).await;

        if let Some(scan) = hls_scan {
            if let Some(spec) = &self.hls {
                sweep_hls(spec, scan, &protected, &mut report).await;
            }
        }
        if let Some(scan) = remux_scan {
            if let Some(spec) = &self.remux {
                sweep_remux(spec, scan, &protected, &mut report).await;
            }
        }
        for spec in &self.temp {
            sweep_temp(spec, self.max_entries, &mut report).await;
        }

        report
    }
}
