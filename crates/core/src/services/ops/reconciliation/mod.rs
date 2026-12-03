//! Crash-only startup reconciliation, run before the server serves a request: it reclaims
//! what a `SIGKILL`ed process left behind — crash-leftover rows, unowned cache artifacts,
//! orphan ffmpeg — and emits one [`StartupReport`].
//!
//! Safety: deletion is path-contained (direct `UUID` children of a canonicalised cache
//! root, symlinks never followed), anything a process we cannot attribute references is
//! kept, and errors never abort the boot.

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

// Public bounds

/// Maximum directory entries one sweep may inspect; the cap keeps boot-time I/O
/// finite and the rest is reported as `truncated` for the scheduled passes.
pub const MAX_SWEEP_ENTRIES: usize = 10_000;

/// The vector is capped so a broken mount cannot produce an unbounded log; the
/// full count is always kept.
pub const MAX_REPORTED_ERRORS: usize = 20;

/// Default grace for a partial remux or an app temporary file.
///
/// Nothing is running at boot and ffmpeg's open/write window is shorter, so any
/// file older than this cannot belong to a live job.
pub const DEFAULT_STALE_PARTIAL_GRACE: Duration = Duration::from_secs(300);

pub const ORPHAN_TERM_GRACE: Duration = Duration::from_secs(2);

pub const ORPHAN_KILL_GRACE: Duration = Duration::from_secs(1);

// Report

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct DatabaseReport {
    pub quick_check: bool,
    /// `PRAGMA wal_checkpoint(TRUNCATE)` succeeded.
    pub wal_checkpoint: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct HlsSweepReport {
    pub session_dirs_removed: u64,
    /// Kept because they are inside the grace window or held by a process that
    /// could not be attributed.
    pub live_dirs_kept: u64,
    /// Entries ignored because they are not app-minted `UUID` directories.
    pub foreign_entries_skipped: u64,
    pub scanned: u64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct RemuxSweepReport {
    pub partials_removed: u64,
    /// Removed past the retry cadence (the partial they point at goes with them).
    pub tombstones_removed: u64,
    /// Removed past the TTL, together with their `.done` marker.
    pub completed_removed: u64,
    /// Markers whose target file was already gone.
    pub orphan_markers_removed: u64,
    pub empty_item_dirs_removed: u64,
    /// Kept because they are fresh or held by an unattributable process.
    pub live_files_kept: u64,
    pub foreign_entries_skipped: u64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct TempSweepReport {
    pub files_removed: u64,
    pub live_files_kept: u64,
    pub scanned: u64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct OrphanProcessReport {
    /// Whether the platform supports process attribution (`/proc`).
    pub supported: bool,
    pub detected: u64,
    pub terminated: u64,
    /// Did not exit inside the bounds; their paths stay protected.
    pub unresponsive: u64,
    /// Reference an app path but are not an `ffmpeg` executable; their paths
    /// stay protected.
    pub unattributable_references: u64,
}

/// Logged by [`StartupReport::log`] and returned by [`StartupReconciler::run`] so
/// tests can assert the safe set exactly.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct StartupReport {
    pub database: DatabaseReport,
    pub pipeline_rows_reset: u64,
    pub queue: QueueRecoveryReport,
    pub hls_sessions_cleared: usize,
    pub remux_in_flight_cleared: usize,
    pub party_rooms_cleared: usize,
    pub hls: HlsSweepReport,
    pub remux: RemuxSweepReport,
    pub temp: TempSweepReport,
    pub orphan_processes: OrphanProcessReport,
    pub truncated: bool,
    /// Total errors observed (the `errors` vector is capped).
    pub error_count: u64,
    pub errors: Vec<String>,
}

impl StartupReport {
    fn record_error(&mut self, context: &str, error: &dyn std::fmt::Display) {
        self.error_count += 1;
        if self.errors.len() < MAX_REPORTED_ERRORS {
            self.errors.push(format!("{context}: {error}"));
        }
    }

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

// Database gate

/// `quick_check` keeps gating the boot (a corrupt database is not servable); the
/// checkpoint reclaims the WAL frames a crash left and keeps the next start compact.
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

// Sweep specifications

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

/// Build it from the boot configuration, attach the services whose ephemeral
/// registries must be reset, then call [`Self::run`] once before the router serves.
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
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_hls_cache(mut self, root: PathBuf, grace: Duration) -> Self {
        self.hls = Some(HlsSweep { root, grace });
        self
    }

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

    pub fn with_download_cache(mut self, root: PathBuf, grace: Duration) -> Self {
        self.temp.push(TempSweep {
            root,
            shape: TempShape::DownloadPart,
            grace,
        });
        self
    }

    pub fn with_image_cache(mut self, root: PathBuf, grace: Duration) -> Self {
        self.temp.push(TempSweep {
            root,
            shape: TempShape::ImageTmp,
            grace,
        });
        self
    }

    pub fn with_hls_service(mut self, service: HlsService) -> Self {
        self.hls_service = Some(service);
        self
    }

    pub fn with_remux_service(mut self, service: RemuxService) -> Self {
        self.remux_service = Some(service);
        self
    }

    pub fn with_party_registry(mut self, registry: PartyRegistry) -> Self {
        self.party_registry = Some(registry);
        self
    }

    pub fn with_database(mut self, report: DatabaseReport) -> Self {
        self.database = report;
        self
    }

    pub fn with_pipeline_rows_reset(mut self, rows: u64) -> Self {
        self.pipeline_rows_reset = rows;
        self
    }

    pub fn with_queue_recovery(mut self, report: QueueRecoveryReport) -> Self {
        self.queue = report;
        self
    }

    pub fn with_max_entries(mut self, max_entries: usize) -> Self {
        self.max_entries = max_entries.max(1);
        self
    }

    /// Phases run in a fixed order: ephemeral registries first (so no in-memory
    /// entry describes a directory about to be swept), then the process scan, then
    /// the filesystem sweeps.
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

        // Collect the app-minted paths a stale ffmpeg could reference, stop the ones
        // we can attribute, and learn which paths an unattributable process holds.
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

        if let Some(scan) = hls_scan
            && let Some(spec) = &self.hls
        {
            sweep_hls(spec, scan, &protected, &mut report).await;
        }
        if let Some(scan) = remux_scan
            && let Some(spec) = &self.remux
        {
            sweep_remux(spec, scan, &protected, &mut report).await;
        }
        for spec in &self.temp {
            sweep_temp(spec, self.max_entries, &mut report).await;
        }

        report
    }
}
