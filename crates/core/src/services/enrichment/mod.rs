//! Metadata enrichment service — turns freshly-scanned media items into
//! fully-populated ones by querying providers for metadata (genres, cast,
//! crew, seasons, artist/album linkage).
//!
//! Technical probing is handled by the standalone [`super::probe::ProbeService`]
//! and its [`ProbeWorkerPool`] — independent of enrichment.
//!
//! This is wired as a distinct operation — not auto-chained to scanning.

use crate::events::{BulkEnrichmentProgress, EventBus, ItemMetadataUpdated};
use crate::{ItemId, LibraryId, MediaMetadataId, ShowId};
use mariner_db::models::media_item::{self, MediaItem};
use mariner_db::models::media_metadata;
#[cfg(test)]
use mariner_db::models::media_metadata::UpsertMetadata;
#[cfg(test)]
use mariner_db::models::{genre, person};
use mariner_db::models::{tv_season, tv_show, LibraryType, ModelError};
use mariner_naming::parse_filename;
use mariner_providers::gateway::Gateway;
use mariner_providers::{
    GatewayError, NfoError, ProviderError, ProviderMetadata, ProviderSearchResult,
};
use mariner_types::ParsedFilename;
// Tests reference items via `models::Foo`.
use crate::parental::ContentRestriction;
use crate::services::parental::assert_item_viewable;
use crate::services::ImageService;
use futures_util::FutureExt;
#[cfg(test)]
use mariner_db::models;
use mariner_db::write_actor::{
    EnrichItemFullResult, EnrichShowFullResult, SqlValue, TableName, WriteActorHandle,
    WriteCommand, WritePriority,
};
use sqlx::SqlitePool;
use std::collections::HashMap;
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

pub(crate) struct EnrichmentCounters {
    total_processed: AtomicU64,
    enqueued_total: AtomicU64,
    enriched: AtomicU64,
    failed: AtomicU64,
    generation: AtomicU64,
    /// Show tasks still in flight for this library — the status must not flip
    /// to 'done' while shows are running (show tasks are deliberately excluded
    /// from the item-only progress counters).
    pending_shows: AtomicU64,
    /// Episodes written by show-first runs (D7) — surfaced on the progress
    /// event so a TV-only run reports meaningful episode progress.
    episodes_written: AtomicU64,
    /// Shows successfully enriched (Issue 4 — show outcomes were previously
    /// invisible in the item counters).
    shows_done: AtomicU64,
    /// Shows whose enrichment failed or timed out (Issue 4).
    shows_failed: AtomicU64,
    /// Whether the current run has been stamped 'running' (via
    /// [`EnrichmentWorkerPool::note_run_started`]) and awaits finalization.
    run_active: AtomicBool,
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
            pending_shows: AtomicU64::new(0),
            episodes_written: AtomicU64::new(0),
            shows_done: AtomicU64::new(0),
            shows_failed: AtomicU64::new(0),
            run_active: AtomicBool::new(false),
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
        self.pending_shows.store(0, Ordering::Relaxed);
        self.episodes_written.store(0, Ordering::Relaxed);
        self.run_active.store(false, Ordering::Relaxed);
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

/// Cap on the incomplete-episode paths the show apply endpoint returns in one
/// response (a show with hundreds of gaps reports the first page plus the
/// true count).
const APPLY_GAPS_PATH_LIMIT: i64 = 20;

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

mod pool;
mod queue;
mod service;

pub use pool::*;
pub use queue::*;
pub use service::*;

#[cfg(test)]
mod tests;
