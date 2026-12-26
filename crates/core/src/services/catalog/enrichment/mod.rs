//! Metadata enrichment: fills freshly-scanned items from providers (genres,
//! cast, crew, seasons, artist/album). It runs as its own operation — never
//! auto-chained to scanning — and probing lives in [`super::probe::ProbeService`].

use crate::events::{BulkEnrichmentProgress, EventBus, ItemMetadataUpdated};
use crate::parental::ContentRestriction;
use crate::services::ImageService;
use crate::services::parental::assert_item_viewable;
use crate::{ItemId, LibraryId, ShowId};
use futures_util::FutureExt;
use mariner_db::models::media_item::{self, MediaItem};
use mariner_db::models::media_metadata;
#[cfg(test)]
use mariner_db::models::media_metadata::UpsertMetadata;
use mariner_db::models::{LibraryType, ModelError, tv_season, tv_show};
#[cfg(test)]
use mariner_db::write_actor::WritePriority;
use mariner_db::write_actor::{
    EnrichItemFullResult, EnrichShowFullResult, SqlValue, TableName, WriteActorHandle, WriteCommand,
};
use mariner_naming::parse_filename;
use mariner_providers::gateway::Gateway;
use mariner_providers::{
    GatewayError, NfoError, ProviderError, ProviderMetadata, ProviderSearchResult,
};
use mariner_types::ParsedFilename;
use sqlx::SqlitePool;
use std::collections::HashMap;
use std::path::Path;
use std::str::FromStr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use thiserror::Error;
use tokio::sync::{mpsc, oneshot};

// Per-library counters

struct EnrichmentCounters {
    total_processed: AtomicU64,
    enqueued_total: AtomicU64,
    enriched: AtomicU64,
    failed: AtomicU64,
    generation: AtomicU64,
    /// Show tasks still in flight for this library: the status must not flip to 'done'
    /// while shows run, since show tasks are excluded from the item-only progress counters.
    pending_shows: AtomicU64,
    /// Episodes written by show-first runs, so a TV-only run reports real episode progress.
    episodes_written: AtomicU64,
    /// Shows successfully enriched (show outcomes do not feed the item counters).
    shows_done: AtomicU64,
    /// Shows whose enrichment failed or timed out.
    shows_failed: AtomicU64,
    /// Tasks enqueued for the current run that have not yet finished or been skipped.
    pending_tasks: AtomicU64,
    /// Whether the current run is stamped 'running' and awaits finalization.
    run_active: AtomicBool,
    /// Set by cancellation: queued tasks are skipped and the run finalizes `cancelled`.
    cancel_requested: AtomicBool,
    /// A std Mutex held for microseconds; `unwrap_or_else` recovers a poisoned guard,
    /// which cannot matter because the data is a plain list.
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
            pending_tasks: AtomicU64::new(0),
            run_active: AtomicBool::new(false),
            cancel_requested: AtomicBool::new(false),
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
        self.pending_tasks.store(0, Ordering::Relaxed);
        self.run_active.store(false, Ordering::Relaxed);
        self.cancel_requested.store(false, Ordering::Relaxed);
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

// Error type

fn show_write_error(error: mariner_db::write_actor::WriteError) -> EnrichmentError {
    if matches!(error, mariner_db::write_actor::WriteError::NotRunning) {
        return EnrichmentError::Provider(ProviderError::ProviderFailure(format!(
            "write actor not available: {error}"
        )));
    }
    EnrichmentError::Repository(ModelError::DatabaseError(error.to_string()))
}

#[derive(Error, Debug)]
#[non_exhaustive]
pub enum EnrichmentError {
    #[error(transparent)]
    Repository(#[from] ModelError),

    #[error(transparent)]
    Provider(#[from] ProviderError),

    #[error(transparent)]
    Gateway(#[from] GatewayError),

    #[error(transparent)]
    Nfo(#[from] NfoError),

    #[error("cannot parse filename: {0}")]
    UnparseableFilename(String),

    #[error("no provider configured for library type: {0:?}")]
    NoProviderConfigured(LibraryType),

    #[error("invalid enrichment request: {0}")]
    InvalidRequest(String),

    #[error("enrichment timed out after {0}s")]
    TimedOut(u64),

    /// A failed re-enrichment would have replaced a verified metadata row with a
    /// filename fallback; the verified row was left untouched.
    #[error("verified metadata preserved; filename fallback was not written: {0}")]
    VerifiedMetadataPreserved(String),

    /// Wiring bug: the binary must attach the on-demand queue at boot.
    #[error("enrichment job queue is not configured")]
    QueueNotConfigured,

    #[error(transparent)]
    Queue(#[from] crate::services::ops::jobs::QueueError),
}

// Report types

#[derive(Debug, Clone, serde::Serialize)]
pub struct EnrichmentReport {
    pub items_processed: usize,
    pub items_enriched: usize,
    pub items_skipped: usize,
    pub items_failed: usize,
    pub failures: Vec<EnrichmentFailure>,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct EnrichmentFailure {
    pub item_id: ItemId,
    pub path: String,
    pub reason: String,
}

/// Cap on incomplete-episode paths returned by one apply response; the rest are
/// counted, not listed.
const APPLY_GAPS_PATH_LIMIT: i64 = 20;

#[derive(Debug, Clone)]
pub enum EnrichmentTask {
    Item {
        item_id: ItemId,
        library_id: LibraryId,
        path: String,
        mtime: i64,
        /// Scan generation, set at enqueue: workers discard tasks whose generation does not
        /// match the pool's, so a new scan cannot double-process items still queued.
        generation: u64,
    },
    /// Enrich a show, its seasons and its episodes. Not generation-gated like items: it
    /// always runs once enqueued, since [`EnrichmentService::enrich_show`] early-exits when
    /// the show is already complete.
    Show {
        show_id: ShowId,
        library_id: LibraryId,
    },
}

mod bulk;
mod episode;
mod gateway;
mod pool;
mod queue;
mod refresh;
mod service;

pub use bulk::*;
pub use gateway::GatewayHandle;
pub use pool::*;
pub use queue::*;
pub use refresh::*;
pub use service::*;

#[cfg(test)]
mod tests;
