//! Trickplay thumbnail sprite service.
//!
//! Generates sprite sheets from video files and serves them on demand for
//! seek-bar thumbnail previews. Generation is fed by on-demand (serve-404)
//! and the manual admin pass through a bounded, playback-polite background
//! worker pool — scans never enqueue trickplay.

use crate::events::EventBus;
use crate::services::ops::jobs::WATCHED_PRIORITY;
use crate::services::{
    EnqueueRequest, JobContext, JobError, JobOutcome, QueueError, QueueService, ServiceError,
};
use crate::{ItemId, LibraryId};
use mariner_db::models::error::ModelError;
use mariner_db::models::library;
use mariner_db::models::media_item;
use mariner_db::models::technical_info;
use mariner_db::models::trickplay::{self as trickplay_repo, TrickplayData, TrickplaySpriteResult};
use mariner_db::write_actor::WriteActorHandle;
use mariner_media::trickplay::{self as trickplay_mod, TrickplayFrame};
use sqlx::SqlitePool;
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use thiserror::Error;

/// Queue kind token for one trickplay generation job.
pub const JOB_KIND: &str = "trickplay";

/// "Is this item being watched right now?" — wired to the HLS sessions.
type WatchGate = Arc<dyn Fn(&ItemId) -> bool + Send + Sync>;

/// Cap on the recent-failure ring kept for the status endpoint.
const MAX_RECENT_FAILURES: usize = 50;

struct TrickplayCounters {
    total_processed: AtomicU64,
    enqueued_total: AtomicU64,
    generated: AtomicU64,
    already_fresh: AtomicU64,
    failed: AtomicU64,
}

impl Default for TrickplayCounters {
    fn default() -> Self {
        Self {
            total_processed: AtomicU64::new(0),
            enqueued_total: AtomicU64::new(0),
            generated: AtomicU64::new(0),
            already_fresh: AtomicU64::new(0),
            failed: AtomicU64::new(0),
        }
    }
}

fn trickplay_counters_for(
    map: &Mutex<HashMap<LibraryId, Arc<TrickplayCounters>>>,
    id: &LibraryId,
) -> Arc<TrickplayCounters> {
    let mut m = map.lock().unwrap_or_else(|e| e.into_inner());
    m.entry(id.clone())
        .or_insert_with(|| Arc::new(TrickplayCounters::default()))
        .clone()
}

// ---------------------------------------------------------------------------
// Error type
// ---------------------------------------------------------------------------

/// Errors specific to trickplay sprite generation and serving.
#[derive(Error, Debug)]
#[non_exhaustive]
pub enum TrickplayServiceError {
    /// The media item does not exist.
    #[error("media item not found: {0}")]
    ItemNotFound(String),

    /// The source media file is missing from disk.
    #[error("source file missing: {0}")]
    FileMissing(String),

    /// Trickplay data has not been generated for this item yet.
    #[error("trickplay data not found for item: {0}")]
    TrickplayNotFound(String),

    /// Duration is not available — item must be probed first.
    #[error("duration not available for item {0} — probe it first")]
    NoDuration(String),

    /// The subprocess runner encountered an error.
    #[error("runner error: {0}")]
    Runner(#[from] trickplay_mod::TrickplayError),

    /// A database error occurred.
    #[error("database error: {0}")]
    Database(String),

    /// An I/O error occurred.
    #[error("I/O error: {0}")]
    Io(String),
}

impl From<ModelError> for TrickplayServiceError {
    fn from(e: ModelError) -> Self {
        match e {
            ModelError::TrickplayNotFound(id) => TrickplayServiceError::TrickplayNotFound(id),
            ModelError::DatabaseError(msg) => TrickplayServiceError::Database(msg),
            other => TrickplayServiceError::Database(other.to_string()),
        }
    }
}

// ---------------------------------------------------------------------------
// Status types
// ---------------------------------------------------------------------------

/// One per-item generation failure recorded by the job handler — the status
/// endpoint's "which items keep failing and why" view. The sweep re-attempts
/// permanently-failing items (corrupt files, unsupported codecs) every pass,
/// so this ring is the only place the admin can see them attributed. Kept
/// in-memory on purpose: failure detail is diagnostic, the job row keeps the
/// authoritative verdict.
#[derive(Debug, Clone, serde::Serialize)]
pub struct TrickplayFailure {
    pub item_id: String,
    pub path: String,
    pub error: String,
}

/// Snapshot of the generation pipeline's current state.
#[derive(Debug, Clone, serde::Serialize)]
pub struct TrickplayPoolStatus {
    pub queue_depth: u64,
    pub total_processed: u64,
    pub generated: u64,
    pub already_fresh: u64,
    pub failed: u64,
    /// Most recent per-item generation failures (bounded ring).
    pub recent_failures: Vec<TrickplayFailure>,
}

// ---------------------------------------------------------------------------
// Service
// ---------------------------------------------------------------------------

/// Report from a manual "generate trickplay now" pass.
#[derive(Debug, Clone)]
pub struct TrickplayGenerateReport {
    /// Items currently missing a fresh sprite — the sweep's target set
    /// (the DB is the queue; nothing is held in memory).
    pub total_pending: i64,
    /// Tasks accepted by the queue (created, or already active).
    pub enqueued: usize,
    /// Tasks dropped because the queue was full — run the pass again later,
    /// or let on-demand generation cover them.
    pub dropped: usize,
}

/// Trickplay sprite generation and serving capability.
#[derive(Clone)]
pub struct TrickplayService {
    pool: SqlitePool,
    write_actor: Option<WriteActorHandle>,
    runner: Arc<dyn trickplay_mod::TrickplayRunner>,
    cache_dir: PathBuf,
    interval_seconds: u32,
    thumb_width: u32,
    thumb_height: u32,
    tile_columns: u32,
    max_concurrent: usize,
    /// Per-item locks for on-demand generation — prevents concurrent enqueues
    /// for the same item (same pattern as SubtitleService discovery_locks).
    generation_locks: Arc<std::sync::Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>>,
    /// Monotonically-increasing counter for insertions into `generation_locks`.
    /// Used to trigger periodic pruning so the map doesn't grow without bound
    /// over months of uptime.
    lock_insert_count: Arc<AtomicU64>,
    events: EventBus,
    /// Shared, so a clone captured by the job registry sees the queue attached
    /// later in boot (the queue needs the registry to exist first).
    queue: Arc<std::sync::OnceLock<QueueService>>,
    /// Per-library counters for the status endpoint (queue depth, generated,
    /// fresh, failed) — the job handler updates them as it drains the queue.
    counters: Arc<Mutex<HashMap<LibraryId, Arc<TrickplayCounters>>>>,
    recent_failures: Arc<Mutex<VecDeque<TrickplayFailure>>>,
    /// Runtime config store — the hot `trickplay.enabled` override gates both
    /// enqueue and the handler.
    config_store: Option<Arc<crate::config_store::ConfigStore>>,
    /// Optional "is this item being watched right now" signal. Watched items
    /// are enqueued at [`WATCHED_PRIORITY`] so the queue's politeness gate can
    /// run them during playback while it defers everything else.
    watch_gate: Arc<std::sync::OnceLock<WatchGate>>,
}

impl TrickplayService {
    /// Create the service.
    // One parameter per config knob — each is a distinct setting surfaced in
    // mariner.toml; bundling them would hide the per-knob defaults at the
    // binary's call site.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        pool: SqlitePool,
        runner: Arc<dyn trickplay_mod::TrickplayRunner>,
        cache_dir: PathBuf,
        interval_seconds: u32,
        thumb_width: u32,
        thumb_height: u32,
        tile_columns: u32,
        max_concurrent: usize,
        events: EventBus,
    ) -> Self {
        assert!(max_concurrent > 0, "max_concurrent must be >= 1");
        Self {
            pool,
            write_actor: None,
            runner,
            cache_dir,
            interval_seconds,
            thumb_width,
            thumb_height,
            tile_columns,
            max_concurrent,
            generation_locks: Arc::new(std::sync::Mutex::new(HashMap::new())),
            lock_insert_count: Arc::new(AtomicU64::new(0)),
            events,
            queue: Arc::new(std::sync::OnceLock::new()),
            counters: Arc::new(Mutex::new(HashMap::new())),
            recent_failures: Arc::new(Mutex::new(VecDeque::new())),
            config_store: None,
            watch_gate: Arc::new(std::sync::OnceLock::new()),
        }
    }

    /// Attach the runtime config store — enables the hot `trickplay.enabled`
    /// gate. Called from the binary crate.
    pub fn with_config_store(mut self, store: Arc<crate::config_store::ConfigStore>) -> Self {
        self.config_store = Some(store);
        self
    }

    /// Attach the on-demand queue. Shared by every clone, so the executor
    /// captured by the job registry becomes queue-aware once boot attaches it.
    pub fn with_queue(self, queue: QueueService) -> Self {
        let _ = self.queue.set(queue);
        self
    }

    /// Attach the "item is being watched now" signal (wired to `HlsService`).
    pub fn with_watch_gate(self, gate: WatchGate) -> Self {
        let _ = self.watch_gate.set(gate);
        self
    }

    /// Per-kind queue concurrency (`[trickplay] max_concurrent`).
    pub fn max_concurrent(&self) -> usize {
        self.max_concurrent
    }

    fn queue(&self) -> Result<&QueueService, ServiceError> {
        self.queue
            .get()
            .ok_or(ServiceError::TrickplayPoolNotConfigured)
    }

    /// Hot global toggle. `None`/absent config store means enabled.
    fn globally_enabled(&self) -> bool {
        let Some(store) = &self.config_store else {
            return true;
        };
        let Some(def) = crate::config::find_setting_def("trickplay.enabled") else {
            return true;
        };
        store.get(def).as_bool() != Some(false)
    }

    fn is_watched(&self, item_id: &ItemId) -> bool {
        self.watch_gate.get().is_some_and(|gate| gate(item_id))
    }

    fn record_failure(&self, item_id: &ItemId, path: &Path, error: &str) {
        let mut ring = self
            .recent_failures
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if ring.len() >= MAX_RECENT_FAILURES {
            ring.pop_front();
        }
        ring.push_back(TrickplayFailure {
            item_id: item_id.to_string(),
            path: path.display().to_string(),
            error: error.to_owned(),
        });
    }

    /// The effective frame interval at this moment — hot DB override wins.
    /// Used for frame-count, manifest, and ffmpeg geometry so the sprite and
    /// its manifest always agree on the same values.
    pub fn effective_interval_seconds(&self) -> u32 {
        self.effective_u32("trickplay.interval_seconds", self.interval_seconds)
    }

    /// The effective thumbnail width at this moment — hot DB override wins.
    pub fn effective_thumb_width(&self) -> u32 {
        self.effective_u32("trickplay.thumb_width", self.thumb_width)
    }

    /// The effective thumbnail height at this moment — hot DB override wins.
    pub fn effective_thumb_height(&self) -> u32 {
        self.effective_u32("trickplay.thumb_height", self.thumb_height)
    }

    /// The effective sprite tile-column count at this moment — hot override wins.
    pub fn effective_tile_columns(&self) -> u32 {
        self.effective_u32("trickplay.tile_columns", self.tile_columns)
    }

    /// Read one hot u32 override from the config store, falling back to the
    /// construction-time value when the store is absent or the key unknown.
    fn effective_u32(&self, key: &str, fallback: u32) -> u32 {
        if let Some(store) = &self.config_store
            && let Some(def) = crate::config::find_setting_def(key)
            && let Some(v) = store.get(def).as_u64()
        {
            return v as u32;
        }
        fallback
    }

    /// Access the database pool (for content-restriction checks in handlers).
    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    /// Attach a WriteActor handle — all writes route through the actor.
    pub fn with_write_actor(mut self, handle: WriteActorHandle) -> Self {
        self.write_actor = Some(handle);
        self
    }

    /// Manual "generate trickplay now" pass — the admin action. Enqueue every
    /// probed item missing a fresh sprite (optionally scoped to one library)
    /// through the shared on-demand queue. The queue's active-scoped dedupe
    /// key means an item already queued or running is not enqueued twice; a
    /// full queue stops the pass and reports the remainder as dropped rather
    /// than stalling the request. Generation itself is polite: it yields to
    /// active playback via the queue's politeness gate.
    pub async fn generate_pending(
        &self,
        library_id: Option<&LibraryId>,
        cap: i64,
    ) -> Result<TrickplayGenerateReport, ServiceError> {
        self.queue()?;
        let (total_pending, items) = tokio::try_join!(
            media_item::count_trickplay_pending(&self.pool, library_id),
            media_item::find_trickplay_pending(&self.pool, library_id, cap),
        )?;
        if items.is_empty() {
            return Ok(TrickplayGenerateReport {
                total_pending,
                enqueued: 0,
                dropped: 0,
            });
        }
        let attempted = items.len();
        let mut enqueued = 0usize;
        for item in items {
            match self.enqueue_item(&item).await {
                Ok(true) => enqueued += 1,
                Ok(false) => {}
                // A full queue drops the remaining batch (they are covered by
                // on-demand generation or a later pass) instead of failing the
                // request — the same contract as the old bounded pool.
                Err(QueueError::Full) => break,
                Err(error) => return Err(error.into()),
            }
        }
        Ok(TrickplayGenerateReport {
            total_pending,
            enqueued,
            dropped: attempted.saturating_sub(enqueued),
        })
    }

    /// Enqueue one generation job. Returns whether a new job was created
    /// (an item already active in the queue coalesces and reports `false`).
    /// `QueueError::Full` propagates so batch callers can stop.
    async fn enqueue_item(&self, item: &media_item::MediaItem) -> Result<bool, QueueError> {
        let queue = self
            .queue
            .get()
            .ok_or(QueueError::WriteActorNotConfigured)?;
        let mut request = EnqueueRequest::new(JOB_KIND)
            .subject(Some(item.id.to_string()))
            .config(serde_json::json!({
                "library_id": item.library_id.to_string(),
            }))
            .dedupe_key(Some(format!("{JOB_KIND}:{}", item.id)));
        if self.is_watched(&item.id) {
            request.priority_override = Some(WATCHED_PRIORITY);
        }
        let outcome = queue.enqueue(request).await?;
        if outcome.is_created() {
            let counters = trickplay_counters_for(&self.counters, &item.library_id);
            counters.enqueued_total.fetch_add(1, Ordering::Relaxed);
        }
        Ok(outcome.is_created())
    }

    /// Generate trickplay data for one item.
    ///
    /// Reads `duration_seconds` from `media_technical_info` — the item must
    /// have been probed first. Freshness guard: skips if source mtime hasn't
    /// changed since last generation.
    pub async fn generate_if_needed(
        &self,
        item_id: ItemId,
        source_path: &Path,
        source_mtime: i64,
    ) -> Result<Option<TrickplayData>, TrickplayServiceError> {
        // Freshness check: the row's source mtime must match AND the sprite
        // file must still exist on disk. A row without its file (cache
        // cleanup, partial write) is treated as stale so generation runs
        // again — the DB row is only ever written after the file, so a
        // fresh row with a missing file means the cache was tampered with.
        match trickplay_repo::find_optional_by_media_item_id(&self.pool, item_id.clone()).await {
            Ok(Some(existing))
                if existing.source_mtime == source_mtime
                    && self.cache_dir.join(&existing.sprite_path).is_file() =>
            {
                tracing::debug!(
                    item_id = %item_id,
                    "trickplay sprite already fresh"
                );
                return Ok(None);
            }
            Err(e) => return Err(e.into()),
            _ => { /* proceed with generation */ }
        }

        // Read duration from technical_info (must be probed first).
        let tech = technical_info::find_optional_by_media_item_id(&self.pool, item_id.clone())
            .await?
            .ok_or_else(|| TrickplayServiceError::NoDuration(item_id.to_string()))?;

        let duration = tech
            .duration_seconds
            .ok_or_else(|| TrickplayServiceError::NoDuration(item_id.to_string()))?;

        if duration <= 0.0 {
            return Err(TrickplayServiceError::NoDuration(item_id.to_string()));
        }

        // Compute frame count and tile rows. Geometry is hot — read the
        // effective values so a settings change applies to the next generation
        // job (the runner reads the same values for the ffmpeg filter graph).
        let interval_seconds = self.effective_interval_seconds();
        let thumb_width = self.effective_thumb_width();
        let thumb_height = self.effective_thumb_height();
        let tile_columns = self.effective_tile_columns();
        let frame_count = (duration / interval_seconds as f64).ceil() as u32;
        let tile_rows = trickplay_mod::tile_rows(frame_count, tile_columns);

        // Build the sprite output path.
        let item_dir = self.cache_dir.join(item_id.to_string());
        tokio::fs::create_dir_all(&item_dir)
            .await
            .map_err(|e| TrickplayServiceError::Io(e.to_string()))?;

        let sprite_filename = "sprite.jpg".to_string();
        let sprite_path = item_dir.join(&sprite_filename);

        // The path stored in the DB is relative to cache_dir: "{item_id}/sprite.jpg".
        let relative_sprite_path = format!("{}/sprite.jpg", item_id);

        // Build the manifest.
        let frames: Vec<TrickplayFrame> = trickplay_mod::build_manifest(
            frame_count,
            interval_seconds,
            thumb_width,
            thumb_height,
            tile_columns,
        );
        let manifest_json = trickplay_mod::manifest_to_json(&frames)?;

        // Spawn ffmpeg. ffmpeg is an external
        // process — waiting for it is I/O, so this is fine in async context
        // (same pattern as probe/subtitle/transcode subprocess calls).
        let runner = Arc::clone(&self.runner);

        tracing::debug!(
            item_id = %item_id,
            path = %source_path.display(),
            duration_secs = duration,
            frame_count,
            tile_rows,
            "trickplay generation started — the sprite file appears only when the full decode pass completes"
        );

        let hwaccel_used = runner
            .generate_sprite_with_codec(
                source_path,
                &sprite_path,
                tile_rows,
                tech.video_codec.as_deref(),
            )
            .await?;

        if hwaccel_used {
            tracing::debug!(
                item_id = %item_id,
                "trickplay sprite generated with hardware acceleration"
            );
        }

        // Store the result.
        let result = TrickplaySpriteResult {
            frame_count: frame_count as i64,
            interval_seconds: interval_seconds as i64,
            thumb_width: thumb_width as i64,
            thumb_height: thumb_height as i64,
            tile_columns: tile_columns as i64,
            tile_rows: tile_rows as i64,
            sprite_path: relative_sprite_path,
            manifest_json,
        };

        let stored = match trickplay_repo::store_trickplay_data(
            &self.pool,
            self.write_actor.as_ref().ok_or_else(|| {
                TrickplayServiceError::Database(
                    "write_actor not set — call with_write_actor()".into(),
                )
            })?,
            item_id,
            &result,
            source_mtime,
        )
        .await
        {
            Ok(stored) => stored,
            Err(e) => {
                // The sprite file was already written. If the row cannot be
                // stored (e.g. the item was deleted mid-generation → FK
                // violation), remove the item dir so the cache doesn't leak
                // an orphaned sprite.
                let _ = tokio::fs::remove_dir_all(&item_dir).await;
                return Err(e.into());
            }
        };

        Ok(Some(stored))
    }

    /// Serve the sprite sheet JPEG for a media item.
    pub async fn get_sprite_path(&self, item_id: ItemId) -> Result<PathBuf, TrickplayServiceError> {
        let data = trickplay_repo::find_by_media_item_id(&self.pool, item_id).await?;
        let path = self.cache_dir.join(&data.sprite_path);

        if !path.is_file() {
            return Err(TrickplayServiceError::FileMissing(
                path.display().to_string(),
            ));
        }

        Ok(path)
    }

    /// Return trickplay metadata for a media item.
    pub async fn get_metadata(
        &self,
        item_id: ItemId,
    ) -> Result<TrickplayData, TrickplayServiceError> {
        trickplay_repo::find_by_media_item_id(&self.pool, item_id)
            .await
            .map_err(Into::into)
    }

    /// Fire-and-forget on-demand generation (self-healing).
    ///
    /// Called when a serve endpoint gets a 404 — the item exists and has
    /// a duration (was probed), but no sprite was ever generated (or its
    /// file is gone). Spawns a background task to generate the sprite so
    /// the next request succeeds. Does NOT block the
    /// current response — the client still gets a 404, but the data will be
    /// there by the time they retry.
    pub async fn generate_on_demand(&self, item_id: ItemId) {
        if self.queue.get().is_none() {
            tracing::warn!("trickplay job queue is not configured — skipping on-demand generation");
            return;
        }
        // Quick pre-check: if a fresh sprite (row AND file) already exists,
        // skip. A row whose file is gone is treated as absent so a deleted or
        // corrupt sprite self-heals on the next request.
        if self.has_present_sprite(&item_id).await {
            return;
        }

        // Quick pre-check: need duration to generate; skip if not probed.
        let tech = match technical_info::find_optional_by_media_item_id(&self.pool, item_id.clone())
            .await
        {
            Ok(Some(t)) => t,
            _ => return,
        };
        if tech.duration_seconds.is_none() {
            return;
        }
        // No video stream (music / audio-only) — ffmpeg's sprite filter graph
        // needs one, so skip instead of failing the pass forever.
        if tech.video_codec.is_none() {
            return;
        }

        // Look up the item's filesystem path, mtime, and library_id.
        let item = match media_item::find_by_id(&self.pool, item_id.clone()).await {
            Ok(i) => i,
            Err(_) => return,
        };

        // Respect the per-library trickplay toggle — if the admin disabled
        // trickplay for this library, don't generate on demand either.
        if let Ok(lib) = library::find_by_id(&self.pool, item.library_id.clone()).await
            && !lib.trickplay_enabled
        {
            tracing::debug!(
                item_id = %item_id,
                library_id = %item.library_id,
                "trickplay disabled for library — skipping on-demand generation"
            );
            return;
        }

        // Spawn the enqueue: the queue insert is durable and bounded, and when
        // the queue is full it fails fast instead of parking the request
        // handler. The 404 is already returned either way; generation completes
        // in the background on the shared admission point.
        let svc = self.clone();
        tokio::spawn(async move {
            // Per-item lock: serializes concurrent on-demand enqueues for the
            // same item and re-checks after the wait, so a burst of 404s for
            // one item enqueues once (the queue's active-scoped dedupe key is
            // the second line of defence).
            let _lock = svc.acquire_generation_lock(item_id.clone()).await;
            if svc.has_present_sprite(&item_id).await {
                return;
            }
            match svc.enqueue_item(&item).await {
                Ok(_) => {
                    tracing::debug!(item_id = %item_id, "on-demand trickplay generation enqueued");
                }
                Err(error) => {
                    tracing::warn!(item_id = %item_id, error = %error, "on-demand trickplay enqueue failed");
                }
            }
        });
    }

    /// True when the item has a trickplay row whose sprite file actually
    /// exists on disk. A row with a missing file counts as absent — the file
    /// is written before the DB row, so a fresh row without its file means
    /// the cache entry was lost and generation should run again.
    async fn has_present_sprite(&self, item_id: &ItemId) -> bool {
        match trickplay_repo::find_optional_by_media_item_id(&self.pool, item_id.clone()).await {
            Ok(Some(data)) => self.cache_dir.join(&data.sprite_path).is_file(),
            _ => false,
        }
    }

    /// Acquire the per-item lock for on-demand generation.
    ///
    /// Same entry-locking scheme as `SubtitleService::acquire_discovery_lock`:
    /// the outer std Mutex guards a HashMap of per-item tokio Mutexes, held
    /// only for the lookup/insert; the inner tokio lock is held across the
    /// whole generation.
    async fn acquire_generation_lock(&self, item_id: ItemId) -> tokio::sync::OwnedMutexGuard<()> {
        let lock = {
            let mut map = self
                .generation_locks
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);

            // Prune stale entries every 100 inserts so the map doesn't grow
            // without bound over months of uptime. An entry is stale when
            // no task holds the lock (Arc strong count == 1, i.e. only the
            // map itself references it).
            let count = self
                .lock_insert_count
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            if count.is_multiple_of(100) {
                map.retain(|_k, v| Arc::strong_count(v) > 1);
                tracing::debug!(
                    entries = map.len(),
                    "pruned stale trickplay generation locks"
                );
            }

            map.entry(item_id.to_string())
                .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
                .clone()
        };
        lock.lock_owned().await
    }

    /// Snapshot of the generation pipeline for the admin status endpoint.
    pub fn status(&self) -> TrickplayPoolStatus {
        let counters = self.counters.lock().unwrap_or_else(|e| e.into_inner());
        let mut enqueued_total = 0u64;
        let mut total_processed = 0u64;
        let mut generated = 0u64;
        let mut already_fresh = 0u64;
        let mut failed = 0u64;
        for c in counters.values() {
            enqueued_total += c.enqueued_total.load(Ordering::Relaxed);
            total_processed += c.total_processed.load(Ordering::Relaxed);
            generated += c.generated.load(Ordering::Relaxed);
            already_fresh += c.already_fresh.load(Ordering::Relaxed);
            failed += c.failed.load(Ordering::Relaxed);
        }
        let recent_failures = self
            .recent_failures
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .cloned()
            .collect();
        TrickplayPoolStatus {
            queue_depth: enqueued_total.saturating_sub(total_processed),
            total_processed,
            generated,
            already_fresh,
            failed,
            recent_failures,
        }
    }

    /// True while tasks for this library are still queued or in flight —
    /// counter-derived (`enqueued > processed`), since trickplay has no
    /// orchestrator hook: it is fed on-demand and by the admin manual pass.
    /// Completion equalizes the counters; a restart resets them, so the
    /// signal can never go stale.
    pub fn active(&self, library_id: &LibraryId) -> bool {
        self.counters
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(library_id)
            .is_some_and(|c| {
                c.enqueued_total.load(Ordering::Relaxed) > c.total_processed.load(Ordering::Relaxed)
            })
    }

    /// Execute one queued `trickplay` job: generate the item's sprite unless
    /// it is already fresh. Progress is the per-library batch event the status
    /// panel already consumes; the job row carries the verdict.
    pub async fn run_job(&self, ctx: JobContext) -> Result<JobOutcome, JobError> {
        if !self.globally_enabled() {
            return Ok(JobOutcome {
                summary: Some("skipped — trickplay disabled".to_owned()),
            });
        }
        if ctx.is_cancelled() {
            return Ok(JobOutcome::default());
        }
        let subject = ctx
            .subject
            .as_deref()
            .ok_or_else(|| JobError::new("trickplay job requires an item subject"))?;
        let item_id = ItemId::parse_str(subject).map_err(|e| JobError::new(e.to_string()))?;
        let item = media_item::find_by_id(&self.pool, item_id.clone())
            .await
            .map_err(|e| JobError::new(format!("load media item: {e}")))?;
        let library_id = item.library_id.clone();
        if let Ok(lib) = library::find_by_id(&self.pool, library_id.clone()).await
            && !lib.trickplay_enabled
        {
            return Ok(JobOutcome {
                summary: Some("skipped — trickplay disabled for library".to_owned()),
            });
        }
        let counters = trickplay_counters_for(&self.counters, &library_id);
        let path = PathBuf::from(&item.path);
        let started = std::time::Instant::now();
        let outcome = self
            .generate_if_needed(item_id.clone(), &path, item.mtime)
            .await;
        let error = outcome.as_ref().err().map(ToString::to_string);
        let summary = match &outcome {
            Ok(Some(data)) => {
                counters.generated.fetch_add(1, Ordering::Relaxed);
                self.events
                    .publish(&crate::events::TrickplayGenerated {
                        item_id: item_id.clone(),
                        library_id: library_id.clone(),
                        frame_count: data.frame_count as u32,
                        elapsed_ms: started.elapsed().as_millis() as u64,
                        hwaccel_used: self.runner.uses_hwaccel(),
                    })
                    .await;
                Some(format!("generated {} frames", data.frame_count))
            }
            Ok(None) => {
                counters.already_fresh.fetch_add(1, Ordering::Relaxed);
                Some("already fresh".to_owned())
            }
            Err(e) => {
                counters.failed.fetch_add(1, Ordering::Relaxed);
                self.record_failure(&item_id, &path, &e.to_string());
                self.events
                    .publish(&crate::events::TrickplayFailed {
                        item_id: item_id.clone(),
                        library_id: library_id.clone(),
                        reason: e.to_string(),
                    })
                    .await;
                tracing::warn!(item_id = %item_id, path = %path.display(), error = %e, "trickplay generation failed");
                None
            }
        };

        // One batch-progress tick per finished job (generated, fresh, or
        // failed) — the same cadence the old worker pool published.
        let done = counters.total_processed.fetch_add(1, Ordering::Relaxed) + 1;
        let total = counters.enqueued_total.load(Ordering::Relaxed);
        let interval = crate::util::progress_interval(done);
        if done.is_multiple_of(interval) || done >= total {
            self.events
                .publish(&crate::events::TrickplayBatchProgress {
                    library_id,
                    done,
                    total,
                    generated: counters.generated.load(Ordering::Relaxed),
                    already_fresh: counters.already_fresh.load(Ordering::Relaxed),
                    failed: counters.failed.load(Ordering::Relaxed),
                })
                .await;
        }

        match error {
            Some(error) => Err(JobError::new(error)),
            None => Ok(JobOutcome { summary }),
        }
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{now_secs, test_db, test_pool};
    use crate::{ItemId, LibraryId};
    use async_trait::async_trait;
    use mariner_db::models::library::LibraryType;
    use mariner_db::models::media_item::{self, NewMediaItem};
    use mariner_db::models::technical_info;
    use mariner_media::probe::ProbedTechnicalInfo;
    use mariner_media::trickplay::TrickplayRunner;
    use sqlx::SqlitePool;
    use std::path::Path;
    use tempfile::TempDir;

    /// A stub runner that writes a minimal valid JPEG file instead of
    /// calling ffmpeg. Lets us exercise the full generate_if_needed path
    /// without requiring ffmpeg on PATH.
    struct StubTrickplayRunner;

    #[async_trait]
    impl TrickplayRunner for StubTrickplayRunner {
        async fn generate_sprite(
            &self,
            _input: &Path,
            output_path: &Path,
            _tile_rows: u32,
        ) -> Result<bool, mariner_media::trickplay::TrickplayError> {
            // Write a minimal valid JPEG (1×1 pixel, ~631 bytes).
            // This is a real JPEG for the file-existence check in get_sprite_path.
            let minimal_jpeg: &[u8] = &[
                0xff, 0xd8, 0xff, 0xe0, 0x00, 0x10, 0x4a, 0x46, 0x49, 0x46, 0x00, 0x01, 0x01, 0x00,
                0x00, 0x01, 0x00, 0x01, 0x00, 0x00, 0xff, 0xdb, 0x00, 0x43, 0x00, 0x08, 0x06, 0x06,
                0x07, 0x06, 0x05, 0x08, 0x07, 0x07, 0x07, 0x09, 0x09, 0x08, 0x0a, 0x0c, 0x14, 0x0d,
                0x0c, 0x0b, 0x0b, 0x0c, 0x19, 0x12, 0x13, 0x0f, 0x14, 0x1d, 0x1a, 0x1f, 0x1e, 0x1d,
                0x1a, 0x1c, 0x1c, 0x20, 0x24, 0x2e, 0x27, 0x20, 0x22, 0x2c, 0x23, 0x1c, 0x1c, 0x28,
                0x37, 0x29, 0x2c, 0x30, 0x31, 0x34, 0x34, 0x34, 0x1f, 0x27, 0x39, 0x3d, 0x38, 0x32,
                0x3c, 0x2e, 0x33, 0x34, 0x32, 0xff, 0xc0, 0x00, 0x0b, 0x08, 0x00, 0x01, 0x00, 0x01,
                0x01, 0x01, 0x11, 0x00, 0xff, 0xc4, 0x00, 0x1f, 0x00, 0x00, 0x01, 0x05, 0x01, 0x01,
                0x01, 0x01, 0x01, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x02,
                0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0a, 0x0b, 0xff, 0xc4, 0x00, 0xb5, 0x10,
                0x00, 0x02, 0x01, 0x03, 0x03, 0x02, 0x04, 0x03, 0x05, 0x05, 0x04, 0x04, 0x00, 0x00,
                0x01, 0x7d, 0x01, 0x02, 0x03, 0x00, 0x04, 0x11, 0x05, 0x12, 0x21, 0x31, 0x41, 0x06,
                0x13, 0x51, 0x61, 0x07, 0x22, 0x71, 0x14, 0x32, 0x81, 0x91, 0xa1, 0x08, 0x23, 0x42,
                0xb1, 0xc1, 0x15, 0x52, 0xd1, 0xf0, 0x24, 0x33, 0x62, 0x72, 0x82, 0x09, 0x0a, 0x16,
                0x17, 0x18, 0x19, 0x1a, 0x25, 0x26, 0x27, 0x28, 0x29, 0x2a, 0x34, 0x35, 0x36, 0x37,
                0x38, 0x39, 0x3a, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0x49, 0x4a, 0x53, 0x54, 0x55,
                0x56, 0x57, 0x58, 0x59, 0x5a, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68, 0x69, 0x6a, 0x73,
                0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7a, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89,
                0x8a, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9a, 0xa2, 0xa3, 0xa4, 0xa5,
                0xa6, 0xa7, 0xa8, 0xa9, 0xaa, 0xb2, 0xb3, 0xb4, 0xb5, 0xb6, 0xb7, 0xb8, 0xb9, 0xba,
                0xc2, 0xc3, 0xc4, 0xc5, 0xc6, 0xc7, 0xc8, 0xc9, 0xca, 0xd2, 0xd3, 0xd4, 0xd5, 0xd6,
                0xd7, 0xd8, 0xd9, 0xda, 0xe1, 0xe2, 0xe3, 0xe4, 0xe5, 0xe6, 0xe7, 0xe8, 0xe9, 0xea,
                0xf1, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8, 0xf9, 0xfa, 0xff, 0xda, 0x00, 0x08,
                0x01, 0x01, 0x00, 0x00, 0x3f, 0x00, 0xd2, 0xcf, 0x20, 0xff, 0xd9,
            ];
            std::fs::write(output_path, minimal_jpeg)
                .map_err(|e| mariner_media::trickplay::TrickplayError::SpawnError(e.to_string()))?;
            Ok(false)
        }

        fn uses_hwaccel(&self) -> bool {
            false
        }
    }

    fn now() -> i64 {
        now_secs()
    }

    async fn insert_test_library(handle: &mariner_db::write_actor::WriteActorHandle) -> LibraryId {
        let t = now();
        crate::test_support::seed_library(
            handle,
            &format!("test_lib_tp_{}", t),
            LibraryType::Movie,
            "",
        )
        .await
        .id
    }

    /// Like `insert_test_library` but with trickplay disabled.
    async fn insert_test_library_trickplay_disabled(
        handle: &mariner_db::write_actor::WriteActorHandle,
    ) -> LibraryId {
        let t = now();
        let lib = crate::test_support::seed_library(
            handle,
            &format!("test_lib_tp_disabled_{}", t),
            LibraryType::Movie,
            "",
        )
        .await;
        // Override the default (true) to false.
        handle
            .update(
                mariner_db::write_actor::WritePriority::Low,
                mariner_db::write_actor::TableName::Libraries,
                vec!["trickplay_enabled"],
                vec![mariner_db::write_actor::SqlValue::integer(0)],
                vec!["id"],
                vec![mariner_db::write_actor::SqlValue::text(lib.id.to_string())],
            )
            .await
            .expect("disable trickplay");
        lib.id
    }

    async fn insert_test_item(
        handle: &mariner_db::write_actor::WriteActorHandle,
        library_id: LibraryId,
    ) -> ItemId {
        insert_test_item_at(handle, library_id, "/v/test.mkv").await
    }

    async fn insert_test_item_at(
        handle: &mariner_db::write_actor::WriteActorHandle,
        library_id: LibraryId,
        path: &str,
    ) -> ItemId {
        let t = now();
        media_item::insert(
            handle,
            &NewMediaItem::builder()
                .library_id(library_id)
                .path(path.to_owned())
                .size(1024)
                .mtime(t)
                .season_id(None)
                .episode_number(None)
                .album_id(None)
                .track_number(None)
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("valid NewMediaItem"),
        )
        .await
        .expect("insert item")
        .id
    }

    async fn insert_tech_info(
        handle: &mariner_db::write_actor::WriteActorHandle,
        pool: &SqlitePool,
        item_id: ItemId,
        duration: f64,
    ) {
        let probed = ProbedTechnicalInfo {
            container: Some("matroska,webm".into()),
            video_codec: Some("h264".into()),
            audio_codec: Some("aac".into()),
            resolution_width: Some(1920),
            resolution_height: Some(1080),
            duration_seconds: Some(duration),
            ..ProbedTechnicalInfo::default()
        };
        technical_info::store_probe_result(pool, handle, item_id, &probed)
            .await
            .expect("store probe result");
    }

    /// Probe an item with NO video stream (music/audio-only) — trickplay
    /// must never target it: the sprite filter graph needs a video stream.
    async fn insert_audio_tech_info(
        handle: &mariner_db::write_actor::WriteActorHandle,
        pool: &SqlitePool,
        item_id: ItemId,
        duration: f64,
    ) {
        let probed = ProbedTechnicalInfo {
            container: Some("mp4".into()),
            video_codec: None,
            audio_codec: Some("aac".into()),
            resolution_width: None,
            resolution_height: None,
            duration_seconds: Some(duration),
            ..ProbedTechnicalInfo::default()
        };
        technical_info::store_probe_result(pool, handle, item_id, &probed)
            .await
            .expect("store probe result");
    }

    fn make_service(pool: SqlitePool, cache_dir: &TempDir) -> TrickplayService {
        TrickplayService::new(
            pool,
            Arc::new(StubTrickplayRunner),
            cache_dir.path().to_path_buf(),
            10,
            320,
            180,
            10,
            2,
            EventBus::new(),
        )
    }

    #[tokio::test]
    async fn generate_if_needed_produces_expected_frame_count() {
        let db = test_db().await;
        let pool = db.pool.clone();
        let lib = insert_test_library(&db.handle).await;
        let item = insert_test_item(&db.handle, lib).await;
        // 125 seconds at 10s interval → 13 frames.
        insert_tech_info(&db.handle, &pool, item.clone(), 125.0).await;
        let cache = TempDir::new().expect("tempdir");
        let svc = make_service(pool.clone(), &cache).with_write_actor(db.handle.clone());

        let result = svc
            .generate_if_needed(item, Path::new("/v/test.mkv"), 100)
            .await
            .expect("generate")
            .expect("new data");

        assert_eq!(result.frame_count, 13);
        assert_eq!(result.interval_seconds, 10);
        assert_eq!(result.thumb_width, 320);
        assert_eq!(result.thumb_height, 180);
        assert_eq!(result.tile_columns, 10);
        // ceil(13/10) = 2 rows.
        assert_eq!(result.tile_rows, 2);
    }

    #[tokio::test]
    async fn manifest_correctly_maps_timestamps_to_positions() {
        let db = test_db().await;
        let pool = db.pool.clone();
        let lib = insert_test_library(&db.handle).await;
        let item = insert_test_item(&db.handle, lib).await;
        // 25 seconds at 10s interval → 3 frames.
        insert_tech_info(&db.handle, &pool, item.clone(), 25.0).await;
        let cache = TempDir::new().expect("tempdir");
        let svc = make_service(pool.clone(), &cache).with_write_actor(db.handle.clone());

        let result = svc
            .generate_if_needed(item, Path::new("/v/test.mkv"), 100)
            .await
            .expect("generate")
            .expect("new data");

        let frames: Vec<mariner_media::trickplay::TrickplayFrame> =
            serde_json::from_str(&result.manifest_json).expect("parse manifest");
        assert_eq!(frames.len(), 3);
        assert_eq!(frames[0].timestamp, 0.0);
        assert_eq!(frames[0].x, 0);
        assert_eq!(frames[0].y, 0);
        assert_eq!(frames[1].timestamp, 10.0);
        assert_eq!(frames[1].x, 320);
        assert_eq!(frames[1].y, 0);
        assert_eq!(frames[2].timestamp, 20.0);
        assert_eq!(frames[2].x, 640);
        assert_eq!(frames[2].y, 0);
    }

    #[tokio::test]
    async fn freshness_guard_skips_unchanged_mtime() {
        let db = test_db().await;
        let pool = db.pool.clone();
        let lib = insert_test_library(&db.handle).await;
        let item = insert_test_item(&db.handle, lib).await;
        insert_tech_info(&db.handle, &pool, item.clone(), 125.0).await;
        let cache = TempDir::new().expect("tempdir");
        let svc = make_service(pool.clone(), &cache).with_write_actor(db.handle.clone());

        // First run: generates.
        let r1 = svc
            .generate_if_needed(item.clone(), Path::new("/v/test.mkv"), 100)
            .await
            .expect("generate");
        assert!(r1.is_some());

        // Second run with same mtime: skipped.
        let r2 = svc
            .generate_if_needed(item, Path::new("/v/test.mkv"), 100)
            .await
            .expect("generate");
        assert!(r2.is_none(), "unchanged mtime should skip");
    }

    #[tokio::test]
    async fn changed_mtime_triggers_re_generation() {
        let db = test_db().await;
        let pool = db.pool.clone();
        let lib = insert_test_library(&db.handle).await;
        let item = insert_test_item(&db.handle, lib).await;
        insert_tech_info(&db.handle, &pool, item.clone(), 125.0).await;
        let cache = TempDir::new().expect("tempdir");
        let svc = make_service(pool.clone(), &cache).with_write_actor(db.handle.clone());

        // First run.
        let r1 = svc
            .generate_if_needed(item.clone(), Path::new("/v/test.mkv"), 100)
            .await
            .expect("generate");
        assert!(r1.is_some());

        // Changed mtime: re-generates.
        let r2 = svc
            .generate_if_needed(item, Path::new("/v/test.mkv"), 200)
            .await
            .expect("generate");
        assert!(r2.is_some(), "changed mtime should re-generate");
    }

    #[tokio::test]
    async fn item_without_duration_returns_error() {
        let db = test_db().await;
        let pool = db.pool.clone();
        let lib = insert_test_library(&db.handle).await;
        let item = insert_test_item(&db.handle, lib).await;
        // No technical_info inserted — duration unavailable.
        let cache = TempDir::new().expect("tempdir");
        let svc = make_service(pool.clone(), &cache).with_write_actor(db.handle.clone());

        let err = svc
            .generate_if_needed(item, Path::new("/v/test.mkv"), 100)
            .await
            .expect_err("should fail without duration");
        assert!(matches!(err, TrickplayServiceError::NoDuration(_)));
    }

    #[tokio::test]
    async fn get_sprite_path_returns_stored_path() {
        let db = test_db().await;
        let pool = db.pool.clone();
        let lib = insert_test_library(&db.handle).await;
        let item = insert_test_item(&db.handle, lib).await;
        insert_tech_info(&db.handle, &pool, item.clone(), 125.0).await;
        let cache = TempDir::new().expect("tempdir");
        let svc = make_service(pool.clone(), &cache).with_write_actor(db.handle.clone());

        svc.generate_if_needed(item.clone(), Path::new("/v/test.mkv"), 100)
            .await
            .expect("generate");

        let path = svc.get_sprite_path(item).await.expect("get path");
        assert!(path.is_file(), "sprite file should exist on disk");
    }

    #[tokio::test]
    async fn get_sprite_path_returns_not_found_for_missing() {
        let pool = test_pool().await;
        let cache = TempDir::new().expect("tempdir");
        let svc = make_service(pool.clone(), &cache);
        let missing = ItemId::new();

        let err = svc
            .get_sprite_path(missing)
            .await
            .expect_err("should be not found");
        assert!(matches!(err, TrickplayServiceError::TrickplayNotFound(_)));
    }

    /// Wire the real `trickplay` descriptor into a started queue. Every clone
    /// of the service shares the queue slot, so handlers and producers agree.
    async fn service_with_queue(
        db: &crate::test_support::TestDb,
        svc: TrickplayService,
    ) -> (TrickplayService, crate::services::QueueService) {
        let queue = crate::services::ops::jobs::start_test_queue(
            vec![crate::services::ops::jobs::scheduler::trickplay_job(
                svc.clone(),
            )],
            db,
        )
        .await;
        (svc.with_queue(queue.clone()), queue)
    }

    /// A runner that counts calls and optionally blocks on a gate.
    struct CountingGateRunner {
        calls: Arc<AtomicU64>,
        gate: Option<Arc<tokio::sync::Semaphore>>,
    }

    impl CountingGateRunner {
        fn counting() -> Self {
            Self {
                calls: Arc::new(AtomicU64::new(0)),
                gate: None,
            }
        }

        fn gated(gate: Arc<tokio::sync::Semaphore>) -> Self {
            Self {
                calls: Arc::new(AtomicU64::new(0)),
                gate: Some(gate),
            }
        }
    }

    #[async_trait]
    impl TrickplayRunner for CountingGateRunner {
        async fn generate_sprite(
            &self,
            _input: &Path,
            _output: &Path,
            _tile_rows: u32,
        ) -> Result<bool, mariner_media::trickplay::TrickplayError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            if let Some(gate) = &self.gate {
                let _permit = gate.acquire().await.map_err(|_| {
                    mariner_media::trickplay::TrickplayError::SpawnError("closed".into())
                })?;
            }
            Ok(false)
        }

        fn uses_hwaccel(&self) -> bool {
            false
        }
    }

    async fn wait_for_calls(calls: &Arc<AtomicU64>, target: u64) {
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            if calls.load(Ordering::SeqCst) >= target {
                return;
            }
            assert!(
                tokio::time::Instant::now() <= deadline,
                "runner never reached {target} calls"
            );
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    }

    #[tokio::test]
    async fn on_demand_generation_produces_data_after_enqueue() {
        let db = test_db().await;
        let pool = db.pool.clone();
        let lib = insert_test_library(&db.handle).await;
        let item = insert_test_item(&db.handle, lib).await;
        insert_tech_info(&db.handle, &pool, item.clone(), 125.0).await;
        let cache = TempDir::new().expect("tempdir");
        let svc = make_service(pool.clone(), &cache).with_write_actor(db.handle.clone());
        let (svc, _queue) = service_with_queue(&db, svc).await;

        let err = svc
            .get_metadata(item.clone())
            .await
            .expect_err("should be not found before generation");
        assert!(matches!(err, TrickplayServiceError::TrickplayNotFound(_)));

        svc.generate_on_demand(item.clone()).await;

        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            if let Ok(data) = svc.get_metadata(item.clone()).await {
                assert_eq!(data.frame_count, 13);
                break;
            }
            assert!(
                tokio::time::Instant::now() <= deadline,
                "on-demand generation never completed"
            );
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    }

    #[tokio::test]
    async fn on_demand_regenerates_when_sprite_file_is_deleted() {
        let db = test_db().await;
        let pool = db.pool.clone();
        let lib = insert_test_library(&db.handle).await;
        let item = insert_test_item(&db.handle, lib.clone()).await;
        insert_tech_info(&db.handle, &pool, item.clone(), 125.0).await;
        let cache = TempDir::new().expect("tempdir");
        let svc = make_service(pool.clone(), &cache).with_write_actor(db.handle.clone());
        let (svc, _queue) = service_with_queue(&db, svc).await;

        svc.generate_on_demand(item.clone()).await;
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        let path = loop {
            if let Ok(path) = svc.get_sprite_path(item.clone()).await {
                break path;
            }
            assert!(
                tokio::time::Instant::now() <= deadline,
                "first pass never finished"
            );
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        };
        assert!(path.is_file());

        tokio::fs::remove_file(&path).await.expect("remove sprite");
        svc.generate_on_demand(item.clone()).await;
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            if path.is_file() {
                break;
            }
            assert!(
                tokio::time::Instant::now() <= deadline,
                "deleted sprite never regenerated"
            );
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    }

    #[tokio::test]
    async fn on_demand_skips_audio_only_items() {
        let db = test_db().await;
        let pool = db.pool.clone();
        let lib = insert_test_library(&db.handle).await;
        let item = insert_test_item(&db.handle, lib).await;
        insert_audio_tech_info(&db.handle, &pool, item.clone(), 125.0).await;
        let cache = TempDir::new().expect("tempdir");
        let svc = make_service(pool.clone(), &cache).with_write_actor(db.handle.clone());
        let (svc, _queue) = service_with_queue(&db, svc).await;

        svc.generate_on_demand(item.clone()).await;
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        let err = svc
            .get_metadata(item)
            .await
            .expect_err("audio-only items must never get a sprite");
        assert!(matches!(err, TrickplayServiceError::TrickplayNotFound(_)));
    }

    #[tokio::test]
    async fn on_demand_respects_library_trickplay_disabled() {
        let db = test_db().await;
        let pool = db.pool.clone();
        let lib = insert_test_library_trickplay_disabled(&db.handle).await;
        let item = insert_test_item(&db.handle, lib).await;
        insert_tech_info(&db.handle, &pool, item.clone(), 125.0).await;
        let cache = TempDir::new().expect("tempdir");
        let svc = make_service(pool.clone(), &cache).with_write_actor(db.handle.clone());
        let (svc, _queue) = service_with_queue(&db, svc).await;

        svc.generate_on_demand(item.clone()).await;
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;

        let err = svc
            .get_metadata(item)
            .await
            .expect_err("should still be not found when library toggle is off");
        assert!(
            matches!(err, TrickplayServiceError::TrickplayNotFound(_)),
            "expected TrickplayNotFound, got {:?}",
            err
        );
    }

    /// The on-demand request path never waits on a running encode: the enqueue
    /// is durable and fast, and the 404 returns immediately.
    #[tokio::test]
    async fn on_demand_generation_does_not_block_while_a_job_is_in_flight() {
        let db = test_db().await;
        let pool = db.pool.clone();
        let lib = insert_test_library(&db.handle).await;
        let fill = insert_test_item_at(&db.handle, lib.clone(), "/v/fill.mkv").await;
        insert_tech_info(&db.handle, &pool, fill.clone(), 125.0).await;
        let ondemand = insert_test_item_at(&db.handle, lib.clone(), "/v/ondemand.mkv").await;
        insert_tech_info(&db.handle, &pool, ondemand.clone(), 125.0).await;

        let gate = Arc::new(tokio::sync::Semaphore::new(0));
        let runner = Arc::new(CountingGateRunner::gated(gate.clone()));
        let cache = TempDir::new().expect("tempdir");
        let svc = TrickplayService::new(
            pool.clone(),
            runner.clone(),
            cache.path().to_path_buf(),
            10,
            320,
            180,
            10,
            1,
            EventBus::new(),
        )
        .with_write_actor(db.handle.clone());
        let (svc, _queue) = service_with_queue(&db, svc).await;

        svc.generate_pending(None, 100).await.expect("enqueue fill");
        wait_for_calls(&runner.calls, 1).await;

        tokio::time::timeout(
            std::time::Duration::from_millis(500),
            svc.generate_on_demand(ondemand.clone()),
        )
        .await
        .expect("generate_on_demand must not block on an in-flight job");

        gate.add_permits(10);
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        while svc.active(&lib) {
            assert!(
                tokio::time::Instant::now() <= deadline,
                "queue never drained after the gate release"
            );
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    }

    #[tokio::test]
    async fn active_is_counter_derived_and_equalizes_after_drain() {
        let db = test_db().await;
        let pool = db.pool.clone();
        let lib = insert_test_library(&db.handle).await;
        let item = insert_test_item(&db.handle, lib.clone()).await;
        insert_tech_info(&db.handle, &pool, item.clone(), 125.0).await;

        let gate = Arc::new(tokio::sync::Semaphore::new(0));
        let runner = Arc::new(CountingGateRunner::gated(gate.clone()));
        let cache = TempDir::new().expect("tempdir");
        let svc = TrickplayService::new(
            pool.clone(),
            runner.clone(),
            cache.path().to_path_buf(),
            10,
            320,
            180,
            10,
            1,
            EventBus::new(),
        )
        .with_write_actor(db.handle.clone());
        let (svc, _queue) = service_with_queue(&db, svc).await;

        assert!(!svc.active(&lib), "fresh pipeline is not active");
        svc.generate_pending(None, 100).await.expect("enqueue");
        wait_for_calls(&runner.calls, 1).await;
        assert!(svc.active(&lib), "in-flight job must report active");

        gate.add_permits(1);
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        while svc.active(&lib) {
            assert!(
                tokio::time::Instant::now() <= deadline,
                "queue never drained"
            );
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert!(!svc.active(&lib), "drained pipeline must not report active");
    }

    /// The politeness gate parks background generation while playback is
    /// active and resumes it once playback ends — without holding a slot.
    #[tokio::test]
    async fn politeness_defers_generation_while_playback_active() {
        let db = test_db().await;
        let pool = db.pool.clone();
        let lib = insert_test_library(&db.handle).await;
        let item = insert_test_item(&db.handle, lib.clone()).await;
        insert_tech_info(&db.handle, &pool, item.clone(), 125.0).await;

        let runner = Arc::new(CountingGateRunner::counting());
        let cache = TempDir::new().expect("tempdir");
        let svc = TrickplayService::new(
            pool.clone(),
            runner.clone(),
            cache.path().to_path_buf(),
            10,
            320,
            180,
            10,
            1,
            EventBus::new(),
        )
        .with_write_actor(db.handle.clone());
        let (svc, queue) = service_with_queue(&db, svc).await;
        let paused = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let gate_paused = paused.clone();
        queue.set_politeness(Arc::new(move |_job| gate_paused.load(Ordering::SeqCst)));

        svc.generate_pending(None, 100).await.expect("enqueue");
        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
        assert_eq!(
            runner.calls.load(Ordering::SeqCst),
            0,
            "politeness-parked job must not start generation"
        );
        assert!(svc.active(&lib), "the queued job still counts as busy");

        paused.store(false, Ordering::SeqCst);
        // A real HLS session end is observed by the parked kind's recheck; tests
        // wake the dispatcher immediately by re-attaching the (now open) gate.
        queue.set_politeness(Arc::new(|_job| false));
        wait_for_calls(&runner.calls, 1).await;
    }

    /// Item-aware politeness: the watched item's own generation runs during
    /// playback (it is enqueued at the watched priority) while other items
    /// defer. Both share the kind's single permit.
    #[tokio::test]
    async fn politeness_runs_the_watched_item_during_playback() {
        let db = test_db().await;
        let pool = db.pool.clone();
        let lib = insert_test_library(&db.handle).await;
        let watched = insert_test_item_at(&db.handle, lib.clone(), "/v/watched.mkv").await;
        let other = insert_test_item_at(&db.handle, lib.clone(), "/v/other.mkv").await;
        insert_tech_info(&db.handle, &pool, watched.clone(), 125.0).await;
        insert_tech_info(&db.handle, &pool, other.clone(), 125.0).await;

        let runner = Arc::new(CountingGateRunner::counting());
        let cache = TempDir::new().expect("tempdir");
        let watched_for_gate = watched.clone();
        let svc = TrickplayService::new(
            pool.clone(),
            runner.clone(),
            cache.path().to_path_buf(),
            10,
            320,
            180,
            10,
            1,
            EventBus::new(),
        )
        .with_write_actor(db.handle.clone())
        .with_watch_gate(Arc::new(move |item_id: &ItemId| {
            *item_id == watched_for_gate
        }));
        let (svc, queue) = service_with_queue(&db, svc).await;
        let watched_subject = watched.to_string();
        queue.set_politeness(Arc::new(move |job| {
            job.subject.as_deref() != Some(watched_subject.as_str())
        }));

        svc.generate_pending(None, 100).await.expect("enqueue");
        wait_for_calls(&runner.calls, 1).await;
        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
        assert_eq!(
            runner.calls.load(Ordering::SeqCst),
            1,
            "only the watched item may generate during playback"
        );
        assert!(svc.active(&lib), "the deferred item still counts as busy");
    }

    /// Cancelling a running generation records the verdict and stops the job.
    #[tokio::test]
    async fn cancelling_a_running_generation_records_cancelled() {
        let db = test_db().await;
        let pool = db.pool.clone();
        let lib = insert_test_library(&db.handle).await;
        let item = insert_test_item(&db.handle, lib).await;
        insert_tech_info(&db.handle, &pool, item.clone(), 125.0).await;

        let gate = Arc::new(tokio::sync::Semaphore::new(0));
        let runner = Arc::new(CountingGateRunner::gated(gate.clone()));
        let cache = TempDir::new().expect("tempdir");
        let svc = TrickplayService::new(
            pool.clone(),
            runner.clone(),
            cache.path().to_path_buf(),
            10,
            320,
            180,
            10,
            1,
            EventBus::new(),
        )
        .with_write_actor(db.handle.clone());
        let (svc, queue) = service_with_queue(&db, svc).await;
        svc.generate_pending(None, 100).await.expect("enqueue");
        wait_for_calls(&runner.calls, 1).await;

        let (rows, _) = queue
            .list(mariner_db::models::job::JobFilter {
                kind: Some(JOB_KIND.to_owned()),
                ..mariner_db::models::job::JobFilter::default()
            })
            .await
            .expect("list");
        let id = rows.first().expect("job row").id.clone();
        queue.cancel(&id, None, true).await.expect("cancel");
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            let job = queue.get(&id).await.expect("job");
            if job.status == crate::JobStatus::Cancelled {
                break;
            }
            assert!(
                tokio::time::Instant::now() <= deadline,
                "cancel never recorded"
            );
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    }

    /// Dedup: an item with a job already queued or in flight is never
    /// enqueued twice; the slot frees when the job completes.
    #[tokio::test]
    async fn enqueue_dedups_an_item_already_queued_or_in_flight() {
        let db = test_db().await;
        let pool = db.pool.clone();
        let lib = insert_test_library(&db.handle).await;
        let item = insert_test_item(&db.handle, lib.clone()).await;
        insert_tech_info(&db.handle, &pool, item.clone(), 125.0).await;
        let record = media_item::find_by_id(&pool, item.clone())
            .await
            .expect("load item");

        let gate = Arc::new(tokio::sync::Semaphore::new(0));
        let runner = Arc::new(CountingGateRunner::gated(gate.clone()));
        let cache = TempDir::new().expect("tempdir");
        let svc = TrickplayService::new(
            pool.clone(),
            runner.clone(),
            cache.path().to_path_buf(),
            10,
            320,
            180,
            10,
            1,
            EventBus::new(),
        )
        .with_write_actor(db.handle.clone());
        let (svc, _queue) = service_with_queue(&db, svc).await;

        assert!(svc.enqueue_item(&record).await.expect("enqueue"));
        // Wait until the first job is actually in-flight (blocked on the gate)
        // before asserting dedupe; politeness/queue timing is not a guarantee.
        wait_for_calls(&runner.calls, 1).await;
        assert!(
            !svc.enqueue_item(&record).await.expect("dedupe"),
            "an active duplicate must coalesce"
        );

        gate.add_permits(1);
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        while svc.active(&lib) {
            assert!(
                tokio::time::Instant::now() <= deadline,
                "queue never drained"
            );
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }

        // The completed job no longer blocks a fresh request. The queue may
        // release its active-scope key a hair after `svc.active` drops, so
        // poll the enqueue rather than assuming the two are simultaneous.
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            if svc.enqueue_item(&record).await.expect("re-enqueue") {
                break;
            }
            assert!(
                tokio::time::Instant::now() <= deadline,
                "the queue never released the completed item's dedupe slot"
            );
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        gate.add_permits(1);
        wait_for_calls(&runner.calls, 2).await;
    }

    /// The admin "generate now" pass: the DB is the queue (probed items
    /// missing a fresh sprite), and the enqueue rides the shared queue.
    #[tokio::test]
    async fn generate_pending_enqueues_probed_items_missing_sprites() {
        let db = test_db().await;
        let pool = db.pool.clone();
        let lib = insert_test_library(&db.handle).await;
        let item = insert_test_item(&db.handle, lib.clone()).await;
        insert_tech_info(&db.handle, &pool, item.clone(), 125.0).await;

        let cache = TempDir::new().expect("tempdir");
        let svc = make_service(pool.clone(), &cache).with_write_actor(db.handle.clone());
        let (svc, _queue) = service_with_queue(&db, svc).await;

        let report = svc
            .generate_pending(None, 100)
            .await
            .expect("generate_pending should succeed");
        assert_eq!(report.total_pending, 1, "one probed item missing a sprite");
        assert_eq!(report.enqueued, 1);
        assert_eq!(report.dropped, 0);

        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        while svc.active(&lib) {
            assert!(
                tokio::time::Instant::now() <= deadline,
                "queue never drained"
            );
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        let report = svc
            .generate_pending(None, 100)
            .await
            .expect("second generate_pending should succeed");
        assert_eq!(
            report.total_pending, 0,
            "sprite now fresh — nothing pending"
        );
        assert_eq!(report.enqueued, 0);
    }
}
