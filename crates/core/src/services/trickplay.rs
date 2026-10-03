//! Trickplay thumbnail sprite service.
//!
//! Generates sprite sheets from video files and serves them on demand for
//! seek-bar thumbnail previews. Generation is fed by on-demand (serve-404)
//! and the manual admin pass through a bounded, playback-polite background
//! worker pool — scans never enqueue trickplay.

use crate::events::EventBus;
use crate::services::ServiceError;
use crate::{ItemId, LibraryId};
use mariner_db::models::error::ModelError;
use mariner_db::models::library;
use mariner_db::models::media_item;
use mariner_db::models::technical_info;
use mariner_db::models::trickplay::{self as trickplay_repo, TrickplayData, TrickplaySpriteResult};
use mariner_db::write_actor::WriteActorHandle;
use mariner_media::trickplay::{self as trickplay_mod, TrickplayFrame};
use sqlx::SqlitePool;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use thiserror::Error;
use tokio::sync::mpsc;
use tokio::sync::Semaphore;

use futures_util::FutureExt;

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
// Pool types
// ---------------------------------------------------------------------------

/// A task enqueued into the background trickplay worker pool.
#[derive(Debug, Clone)]
pub struct TrickplayTask {
    pub item_id: ItemId,
    pub library_id: LibraryId,
    pub path: PathBuf,
    pub mtime: i64,
}

/// One per-item generation failure recorded by the worker pool — the status
/// endpoint's "which items keep failing and why" view. The sweep re-attempts
/// permanently-failing items (corrupt files, unsupported codecs) every pass,
/// so this ring is the only place the admin can see them attributed. Kept
/// in-memory on purpose: the DB stays the queue, and failures are diagnostic.
#[derive(Debug, Clone, serde::Serialize)]
pub struct TrickplayFailure {
    pub item_id: String,
    pub path: String,
    pub error: String,
}

/// Snapshot of the worker pool's current state.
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
    /// Tasks accepted by the worker pool (fit in the bounded channel).
    pub enqueued: usize,
    /// Tasks dropped because the channel was full — run the pass again
    /// later, or let on-demand generation cover them.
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
    semaphore: Arc<Semaphore>,
    /// Per-item locks for on-demand generation — prevents concurrent spawns
    /// for the same item (same pattern as SubtitleService discovery_locks).
    generation_locks: Arc<std::sync::Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>>,
    /// Monotonically-increasing counter for insertions into `generation_locks`.
    /// Used to trigger periodic pruning so the map doesn't grow without bound
    /// over months of uptime.
    lock_insert_count: Arc<AtomicU64>,
    events: EventBus,
    /// Optional background worker pool for on-demand generation. When set,
    /// `generate_on_demand` enqueues into the pool instead of spawning a
    /// standalone task — this routes all ffmpeg concurrency through one place.
    worker_pool: Option<TrickplayWorkerPool>,
    /// Runtime config store — forwarded to the worker pool so the hot
    /// `trickplay.enabled` override gates enqueue.
    config_store: Option<Arc<crate::config_store::ConfigStore>>,
}

impl TrickplayService {
    /// Create the service.
    // One parameter per config knob — each is a distinct setting surfaced in
    // mariner.toml; bundling them would hide the per-knob defaults at the
    // binary's call site (deliberate ADR-020 exception).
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
            semaphore: Arc::new(Semaphore::new(max_concurrent)),
            generation_locks: Arc::new(std::sync::Mutex::new(HashMap::new())),
            lock_insert_count: Arc::new(AtomicU64::new(0)),
            events,
            worker_pool: None,
            config_store: None,
        }
    }

    /// Attach the runtime config store — enables the hot `trickplay.enabled`
    /// gate on the worker pool. Called from the binary crate.
    pub fn with_config_store(mut self, store: Arc<crate::config_store::ConfigStore>) -> Self {
        self.config_store = Some(store);
        self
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
        if let Some(store) = &self.config_store {
            if let Some(def) = crate::config::find_setting_def(key) {
                if let Some(v) = store.get(def).as_u64() {
                    return v as u32;
                }
            }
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

    /// Inject the background worker pool so `generate_on_demand` enqueues
    /// into it instead of spawning a standalone task.
    pub fn with_pool(mut self, pool: TrickplayWorkerPool) -> Self {
        self.worker_pool = Some(pool);
        self
    }

    /// Manual "generate trickplay now" pass — the admin action. Enqueue every
    /// probed item missing a fresh sprite (optionally scoped to one library),
    /// in one bounded batch, through the shared worker pool. The enqueue is
    /// non-blocking (`try_enqueue`), so a saturated pool drops the overflow
    /// and reports it rather than stalling the request. Generation itself is
    /// polite: it yields to active playback via the pool's politeness gate.
    pub async fn generate_pending(
        &self,
        library_id: Option<&LibraryId>,
        cap: i64,
    ) -> Result<TrickplayGenerateReport, ServiceError> {
        let pool = self
            .worker_pool
            .as_ref()
            .ok_or(ServiceError::TrickplayPoolNotConfigured)?;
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
        let tasks: Vec<TrickplayTask> = items
            .into_iter()
            .map(|item| TrickplayTask {
                item_id: item.id,
                library_id: item.library_id,
                path: std::path::PathBuf::from(&item.path),
                mtime: item.mtime,
            })
            .collect();
        let attempted = tasks.len();
        let enqueued = pool.try_enqueue(tasks);
        Ok(TrickplayGenerateReport {
            total_pending,
            enqueued,
            dropped: attempted.saturating_sub(enqueued),
        })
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
        if let Ok(lib) = library::find_by_id(&self.pool, item.library_id.clone()).await {
            if !lib.trickplay_enabled {
                tracing::debug!(
                    item_id = %item_id,
                    library_id = %item.library_id,
                    "trickplay disabled for library — skipping on-demand generation"
                );
                return;
            }
        }

        // Route through the background worker pool when available — keeps all
        // ffmpeg concurrency in one place instead of spawning a separate
        // semaphore-guarded task. Spawn the enqueue: the pool channel is
        // bounded, and when it is saturated (a manual pass, concurrent
        // on-demand requests) `enqueue().await` would park the request
        // handler until a slot frees — minutes, since only a completed job
        // frees one. The 404 is already returned either way; generation
        // completes in the background.
        if let Some(ref pool) = self.worker_pool {
            let pool = pool.clone();
            let svc = self.clone();
            tokio::spawn(async move {
                // Per-item lock: serializes concurrent on-demand spawns for
                // the same item and re-checks after the wait, so a burst of
                // 404s for one item enqueues once instead of piling
                // duplicates into the channel.
                let _lock = svc.acquire_generation_lock(item_id.clone()).await;
                if svc.has_present_sprite(&item_id).await {
                    return;
                }
                pool.enqueue(vec![TrickplayTask {
                    item_id: item_id.clone(),
                    library_id: item.library_id.clone(),
                    path: PathBuf::from(&item.path),
                    mtime: item.mtime,
                }])
                .await;
            });
            return;
        }

        // Fallback: fire-and-forget background task with its own semaphore
        // (kept for when no pool is configured).
        let svc = self.clone();
        let sem = Arc::clone(&self.semaphore);
        tokio::spawn(async move {
            let _lock = svc.acquire_generation_lock(item_id.clone()).await;
            let _permit = match sem.acquire().await {
                Ok(p) => p,
                Err(_) => return,
            };
            // Double-check: another task may have generated it while we waited.
            if svc.has_present_sprite(&item_id).await {
                return;
            }
            match svc
                .generate_if_needed(item_id.clone(), Path::new(&item.path), item.mtime)
                .await
            {
                Ok(Some(_)) => {
                    tracing::info!(item_id = %item_id, "on-demand trickplay generation succeeded");
                }
                Ok(None) => { /* already fresh — raced */ }
                Err(e) => {
                    tracing::warn!(item_id = %item_id, error = %e, "on-demand trickplay generation failed");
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

    /// Spawn a background worker pool that processes trickplay tasks.
    ///
    /// The pool lives until dropped. Workers pull from a bounded channel
    /// (`4× max_concurrent`), acquire semaphore permits to bound concurrency,
    /// and call
    /// [`generate_if_needed`](Self::generate_if_needed) per task. Events are
    /// published for every item outcome.
    pub fn spawn_pool(self) -> TrickplayWorkerPool {
        // Bounded: 4× the worker count keeps workers fed without buffering a
        // huge first scan's entire task set in memory.
        let capacity = (4 * self.max_concurrent).max(1);
        let (tx, rx) = mpsc::channel::<TrickplayTask>(capacity);
        let rx = Arc::new(tokio::sync::Mutex::new(rx));

        let pending = Arc::new(AtomicU64::new(0));
        // Item ids with a task queued, parked by politeness, or in flight —
        // the dedup gate: an on-demand 404 (or repeated poll) for an item
        // that already has a task must not pile up duplicate full-file
        // decodes (the worker removes the id when the task completes).
        let queued: Arc<Mutex<HashSet<String>>> = Arc::new(Mutex::new(HashSet::new()));
        let counters: Arc<Mutex<HashMap<LibraryId, Arc<TrickplayCounters>>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let recent_failures: Arc<Mutex<VecDeque<TrickplayFailure>>> =
            Arc::new(Mutex::new(VecDeque::new()));

        let events = self.events.clone();

        // Shared politeness handle — set after spawn (main wires it to the
        // HLS service's active-session count once both services exist).
        let politeness: PolitenessGate = Arc::new(std::sync::Mutex::new(None));

        // Defense-in-depth: `TrickplayService::new` asserts max_concurrent > 0,
        // but guard here too so a future refactor that bypasses the assert
        // doesn't silently create a pool with zero workers.
        if self.max_concurrent == 0 {
            tracing::warn!(
                "trickplay pool spawned with max_concurrent=0 — no workers will process tasks"
            );
        }

        for _ in 0..self.max_concurrent {
            let svc = self.clone();
            let rx = Arc::clone(&rx);
            let pending = Arc::clone(&pending);
            let queued = Arc::clone(&queued);
            let counters = Arc::clone(&counters);
            let recent_failures = Arc::clone(&recent_failures);
            let events = events.clone();
            let sem = Arc::clone(&svc.semaphore);
            let politeness = Arc::clone(&politeness);

            tokio::spawn(async move {
                loop {
                    let task = {
                        let mut rx = rx.lock().await;
                        rx.recv().await
                    };
                    let task = match task {
                        Some(t) => t,
                        None => break, // channel closed — pool is being dropped
                    };

                    // Polite, item-aware: while a transcode session is live
                    // for a DIFFERENT item, park this worker and poll instead
                    // of starting another ffmpeg job on the same GPU. The task
                    // stays held until the other playback ends — background
                    // sprites defer, they are never lost. The item being
                    // watched runs immediately (one bounded decode alongside
                    // the encode is fine — on-demand generation provably runs
                    // during playback), so the viewer gets previews DURING
                    // the first watch.
                    loop {
                        let paused = politeness
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .as_ref()
                            .is_some_and(|f| f(task.item_id.clone()));
                        if !paused {
                            break;
                        }
                        tokio::time::sleep(POLITENESS_POLL).await;
                    }

                    pending.fetch_sub(1, Ordering::Relaxed);

                    let _permit = match sem.acquire().await {
                        Ok(p) => p,
                        Err(_) => break,
                    };

                    let svc = svc.clone();
                    let events = events.clone();
                    let counters = Arc::clone(&counters);
                    let lid = task.library_id.clone();

                    // Wrap the per-item work in catch_unwind so a panic in
                    // generate_if_needed doesn't kill the worker slot forever.
                    let outcome = std::panic::AssertUnwindSafe(async {
                        let start = std::time::Instant::now();
                        match svc
                            .generate_if_needed(task.item_id.clone(), &task.path, task.mtime)
                            .await
                        {
                            Ok(Some(data)) => {
                                let elapsed = start.elapsed().as_millis() as u64;
                                let c = trickplay_counters_for(&counters, &lid);
                                c.generated.fetch_add(1, Ordering::Relaxed);
                                events
                                    .publish(&crate::events::TrickplayGenerated {
                                        item_id: task.item_id.clone(),
                                        library_id: task.library_id.clone(),
                                        frame_count: data.frame_count as u32,
                                        elapsed_ms: elapsed,
                                        hwaccel_used: svc.runner.uses_hwaccel(),
                                    })
                                    .await;
                            }
                            Ok(None) => {
                                let c = trickplay_counters_for(&counters, &lid);
                                c.already_fresh.fetch_add(1, Ordering::Relaxed);
                            }
                            Err(e) => {
                                let c = trickplay_counters_for(&counters, &lid);
                                c.failed.fetch_add(1, Ordering::Relaxed);
                                {
                                    let mut ring =
                                        recent_failures.lock().unwrap_or_else(|e| e.into_inner());
                                    if ring.len() >= MAX_RECENT_FAILURES {
                                        ring.pop_front();
                                    }
                                    ring.push_back(TrickplayFailure {
                                        item_id: task.item_id.to_string(),
                                        path: task.path.display().to_string(),
                                        error: e.to_string(),
                                    });
                                }
                                tracing::warn!(
                                    item_id = %task.item_id,
                                    path = %task.path.display(),
                                    error = %e,
                                    "trickplay pool worker: generation failed"
                                );
                                events
                                    .publish(&crate::events::TrickplayFailed {
                                        item_id: task.item_id.clone(),
                                        library_id: task.library_id.clone(),
                                        reason: e.to_string(),
                                    })
                                    .await;
                            }
                        }
                        let c = trickplay_counters_for(&counters, &lid);
                        let prev = c.total_processed.fetch_add(1, Ordering::Relaxed);
                        let tp = prev + 1;
                        let total = c.enqueued_total.load(Ordering::Relaxed);

                        let interval = crate::util::progress_interval(tp);
                        if tp.is_multiple_of(interval) || tp >= total {
                            events
                                .publish(&crate::events::TrickplayBatchProgress {
                                    library_id: lid.clone(),
                                    done: tp,
                                    total,
                                    generated: c.generated.load(Ordering::Relaxed),
                                    already_fresh: c.already_fresh.load(Ordering::Relaxed),
                                    failed: c.failed.load(Ordering::Relaxed),
                                })
                                .await;
                        }
                    })
                    .catch_unwind()
                    .await;

                    if let Err(panic) = outcome {
                        let c = trickplay_counters_for(&counters, &lid);
                        c.failed.fetch_add(1, Ordering::Relaxed);
                        c.total_processed.fetch_add(1, Ordering::Relaxed);
                        let msg = panic
                            .downcast_ref::<&str>()
                            .map(|s| s.to_string())
                            .or_else(|| panic.downcast_ref::<String>().cloned())
                            .unwrap_or_else(|| "unknown panic".to_owned());
                        tracing::error!(
                            item_id = %task.item_id,
                            path = %task.path.display(),
                            panic = %msg,
                            "trickplay pool worker: task panicked — continuing"
                        );
                        let mut ring = recent_failures.lock().unwrap_or_else(|e| e.into_inner());
                        if ring.len() >= MAX_RECENT_FAILURES {
                            ring.pop_front();
                        }
                        ring.push_back(TrickplayFailure {
                            item_id: task.item_id.to_string(),
                            path: task.path.display().to_string(),
                            error: format!("worker panic: {msg}"),
                        });
                    }

                    // The task is done (generated, fresh, failed, or panicked)
                    // — release its dedup slot so a later on-demand 404 or
                    // poll can enqueue a fresh attempt.
                    queued
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .remove(task.item_id.as_str());
                }
            });
        }

        TrickplayWorkerPool {
            tx,
            pending,
            queued,
            counters,
            recent_failures,
            config_store: self.config_store.clone(),
            politeness,
        }
    }
}

// ---------------------------------------------------------------------------
// Background worker pool
// ---------------------------------------------------------------------------

/// Background worker pool for trickplay sprite generation.
///
/// Accepts tasks via [`enqueue`](TrickplayWorkerPool::enqueue) and processes
/// them with up to `max_concurrent` parallel ffmpeg jobs. Publishes
/// `TrickplayGenerated`, `TrickplayFailed`, and `TrickplayBatchProgress`
/// domain events per item. Workers exit when the pool is dropped.
///
/// **Polite and deduplicated by default:** the pool never blocks its producers
/// — the admin sweep and on-demand feeds use [`try_enqueue`](TrickplayWorkerPool::try_enqueue),
/// which drops on a full channel instead of backpressuring its callers.
/// Generation itself yields while a transcode session is live — except for
/// the item being watched, whose preview is wanted right now (the optional
/// item-aware politeness gate) — so background sprites never compete with
/// playback for the GPU. An item with a task already queued or in flight is
/// never enqueued twice (repeated on-demand 404s must not pile up full-file
/// decodes).
#[derive(Clone)]
pub struct TrickplayWorkerPool {
    tx: mpsc::Sender<TrickplayTask>,
    /// Queue depth for the status endpoint.
    pending: Arc<AtomicU64>,
    /// Item ids with a task queued, politeness-parked, or in flight — the
    /// dedup gate. Removed when the task completes.
    queued: Arc<Mutex<HashSet<String>>>,
    counters: Arc<Mutex<HashMap<LibraryId, Arc<TrickplayCounters>>>>,
    /// Bounded ring of the most recent per-item generation failures — lets
    /// the status endpoint attribute failures to specific items.
    recent_failures: Arc<Mutex<VecDeque<TrickplayFailure>>>,
    /// Runtime config store — when present, the hot `trickplay.enabled`
    /// override gates every enqueue.
    config_store: Option<Arc<crate::config_store::ConfigStore>>,
    /// Optional politeness predicate: when it returns `true` for a task's
    /// item, the worker parks before starting the job and polls again —
    /// background generation yields to active playback (HLS encode + VAAPI
    /// decode on the same GPU) for every item EXCEPT the one being watched.
    politeness: PolitenessGate,
}

/// How often a politeness-parked worker re-checks whether it may generate.
const POLITENESS_POLL: std::time::Duration = std::time::Duration::from_millis(250);

/// Cap on the recent-failure ring kept for the status endpoint.
const MAX_RECENT_FAILURES: usize = 50;

/// The politeness predicate slot: an optional closure deciding, per task
/// item, whether background generation should defer (true = park). Wrapped in
/// an `Arc<Mutex<Option<...>>>` so `set_politeness` can attach the predicate
/// after the pool spawns, from the binary's wiring code.
type PolitenessGate = Arc<std::sync::Mutex<Option<Arc<dyn Fn(ItemId) -> bool + Send + Sync>>>>;

impl TrickplayWorkerPool {
    /// Current pool status for the status endpoint — the per-library counters
    /// are aggregated so the reported numbers are the real totals, not zeros.
    pub fn status(&self) -> TrickplayPoolStatus {
        let counters = self.counters.lock().unwrap_or_else(|e| e.into_inner());
        let mut total_processed = 0u64;
        let mut generated = 0u64;
        let mut already_fresh = 0u64;
        let mut failed = 0u64;
        for c in counters.values() {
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
            queue_depth: self.pending.load(std::sync::atomic::Ordering::Relaxed),
            total_processed,
            generated,
            already_fresh,
            failed,
            recent_failures,
        }
    }

    /// Enqueue a batch of trickplay tasks. Non-blocking — returns immediately.
    ///
    /// Tasks are deduplicated per item: an item with a task already queued,
    /// politeness-parked, or in flight is skipped (repeated on-demand 404s and
    /// the UI's retry polls must not pile up full-file decodes). Accepted tasks
    /// bump the pending counter so the status endpoint reflects accurate queue
    /// depth; if the channel is closed (all workers exited), the reservation is
    /// rolled back and a warning is logged.
    ///
    /// The channel is **bounded** (`4× max_concurrent`): when workers are
    /// saturated, `send().await` applies backpressure to the enqueuer instead
    /// of letting the queue grow without bound.
    pub async fn enqueue(&self, tasks: Vec<TrickplayTask>) {
        if tasks.is_empty() {
            return;
        }
        // Hot global toggle: when the runtime store says trickplay is
        // disabled, drop the batch silently (per-library flags are still
        // checked by the worker path).
        if let Some(store) = &self.config_store {
            if let Some(def) = crate::config::find_setting_def("trickplay.enabled") {
                if store.get(def).as_bool() == Some(false) {
                    tracing::debug!(
                        count = tasks.len(),
                        "trickplay globally disabled — dropping enqueued tasks"
                    );
                    return;
                }
            }
        }
        let lid = tasks[0].library_id.clone();
        let c = trickplay_counters_for(&self.counters, &lid);
        let mut sent = 0u64;
        for task in tasks {
            // Dedup: an item with a task already queued, parked by politeness,
            // or in flight is never enqueued again (repeated on-demand 404s
            // and the UI's retry polls must not pile up full-file decodes).
            let item_key = task.item_id.as_str().to_owned();
            {
                let mut queued = self.queued.lock().unwrap_or_else(|e| e.into_inner());
                if !queued.insert(item_key.clone()) {
                    continue;
                }
            }
            if self.tx.send(task).await.is_err() {
                // Undo the reservation: the task was not accepted.
                self.queued
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(&item_key);
                tracing::warn!(
                    "trickplay pool channel closed — remaining tasks could not be enqueued"
                );
                return;
            }
            sent += 1;
        }
        if sent > 0 {
            c.enqueued_total.fetch_add(sent, Ordering::Relaxed);
            self.pending.fetch_add(sent, Ordering::Relaxed);
        }
    }

    /// Enqueue a batch WITHOUT ever blocking the caller.
    ///
    /// Sends with `try_send` and stops at the first full channel, returning
    /// the number of tasks accepted. Dropped tasks are simply not queued —
    /// they are covered by on-demand generation (serve-404) or a later
    /// manual pass. The pool's other producers (on-demand, the admin sweep)
    /// must never wait on the trickplay channel: that backpressure
    /// is what stalled first-run probing and scan completion at ~1 sprite/s.
    /// Counters (`enqueued_total`/`pending`) only count accepted tasks, so
    /// the busy gate stays accurate.
    pub fn try_enqueue(&self, tasks: Vec<TrickplayTask>) -> usize {
        if tasks.is_empty() {
            return 0;
        }
        // Hot global toggle — same gate as [`Self::enqueue`].
        if let Some(store) = &self.config_store {
            if let Some(def) = crate::config::find_setting_def("trickplay.enabled") {
                if store.get(def).as_bool() == Some(false) {
                    tracing::debug!(
                        count = tasks.len(),
                        "trickplay globally disabled — dropping enqueued tasks"
                    );
                    return 0;
                }
            }
        }
        let lid = tasks[0].library_id.clone();
        let c = trickplay_counters_for(&self.counters, &lid);
        let mut accepted = 0usize;
        for task in tasks {
            // Dedup — same gate as [`Self::enqueue`]: one task per item.
            let item_key = task.item_id.as_str().to_owned();
            {
                let mut queued = self.queued.lock().unwrap_or_else(|e| e.into_inner());
                if !queued.insert(item_key.clone()) {
                    continue;
                }
            }
            if self.tx.try_send(task).is_err() {
                // Undo the reservation: the task was not accepted.
                self.queued
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(&item_key);
                break; // channel full — stop; the caller never waits on us
            }
            accepted += 1;
        }
        if accepted > 0 {
            c.enqueued_total
                .fetch_add(accepted as u64, Ordering::Relaxed);
            self.pending.fetch_add(accepted as u64, Ordering::Relaxed);
        }
        accepted
    }

    /// Attach the politeness predicate: when it returns `true` for a task's
    /// item, background generation parks its workers and defers until it
    /// returns `false`. Main wires it to the HLS service's active-session
    /// state after both services exist — deferring every item EXCEPT the one
    /// being watched.
    pub fn set_politeness(&self, predicate: Arc<dyn Fn(ItemId) -> bool + Send + Sync>) {
        *self.politeness.lock().unwrap_or_else(|e| e.into_inner()) = Some(predicate);
    }

    /// True while tasks for this library are still in flight — counter-derived
    /// (`enqueued > processed`), since trickplay has no orchestrator hook: it
    /// is fed on-demand and by the admin manual pass, so there is no
    /// `note_run_started` setter. Completion equalizes the counters; a restart
    /// empties the pool, so the signal can never go stale.
    ///
    /// No `max_concurrent` guard: [`TrickplayService::new`] asserts
    /// `max_concurrent > 0`, so the pool always has workers when it exists.
    pub fn active(&self, library_id: &LibraryId) -> bool {
        self.counters
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(library_id)
            .is_some_and(|c| {
                c.enqueued_total.load(Ordering::Relaxed) > c.total_processed.load(Ordering::Relaxed)
            })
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

    #[tokio::test]
    async fn on_demand_generation_produces_data_after_spawn() {
        let db = test_db().await;
        let pool = db.pool.clone();
        let lib = insert_test_library(&db.handle).await;
        let item = insert_test_item(&db.handle, lib).await;
        insert_tech_info(&db.handle, &pool, item.clone(), 125.0).await;
        let cache = TempDir::new().expect("tempdir");
        let svc = make_service(pool.clone(), &cache).with_write_actor(db.handle.clone());

        // Verify no trickplay data exists yet.
        let err = svc
            .get_metadata(item.clone())
            .await
            .expect_err("should be not found before generation");
        assert!(matches!(err, TrickplayServiceError::TrickplayNotFound(_)));

        // Trigger on-demand generation (this spawns a background task).
        svc.generate_on_demand(item.clone()).await;

        // Give the background task time to complete (it runs in a spawned task).
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;

        // Now the data should exist.
        let data = svc
            .get_metadata(item)
            .await
            .expect("data should exist after on-demand generation");
        assert_eq!(data.frame_count, 13);
    }

    #[tokio::test]
    async fn on_demand_regenerates_when_sprite_file_is_deleted() {
        let db = test_db().await;
        let pool = db.pool.clone();
        let lib = insert_test_library(&db.handle).await;
        let item = insert_test_item(&db.handle, lib).await;
        insert_tech_info(&db.handle, &pool, item.clone(), 125.0).await;
        let cache = TempDir::new().expect("tempdir");
        let svc = make_service(pool.clone(), &cache).with_write_actor(db.handle.clone());

        // First on-demand pass produces the sprite (row + file).
        svc.generate_on_demand(item.clone()).await;
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        let path = svc
            .get_sprite_path(item.clone())
            .await
            .expect("sprite exists after first pass");
        assert!(path.is_file());

        // Simulate the cache entry being lost: the DB row stays, the file
        // goes. The row alone must NOT count as "present".
        tokio::fs::remove_file(&path).await.expect("remove sprite");

        // A second on-demand pass must regenerate — a fresh row with a
        // missing file self-heals instead of being skipped.
        svc.generate_on_demand(item.clone()).await;
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        let path = svc
            .get_sprite_path(item.clone())
            .await
            .expect("sprite regenerated after second pass");
        assert!(
            path.is_file(),
            "deleted sprite file must be regenerated on demand"
        );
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

        // On-demand must silently skip — no sprite can be produced without a
        // video stream (music/audio-only), so nothing should ever be written.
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

        // Trigger on-demand — should be silently skipped because the
        // library has trickplay_enabled = false.
        svc.generate_on_demand(item.clone()).await;

        // Give any background task time to complete (there shouldn't be one).
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;

        // Trickplay data must NOT exist — the toggle blocked generation.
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

    /// Regression test for the on-demand request path: `generate_on_demand`
    /// must return promptly even when the pool channel is saturated (a manual
    /// pass, concurrent on-demand requests). The old code awaited the blocking
    /// `pool.enqueue` inline, parking the HTTP handler until a full ffmpeg job
    /// freed a slot — minutes. The enqueue is now spawned, so the 404 returns
    /// immediately and generation completes in the background.
    #[tokio::test]
    async fn on_demand_generation_never_blocks_on_a_saturated_pool() {
        let db = test_db().await;
        let pool = db.pool.clone();
        let lib = insert_test_library(&db.handle).await;
        // Distinct items (paths are unique per library) so the per-item dedup
        // lets all five fills through — the goal is a saturated channel.
        let mut fill_tasks = Vec::new();
        for i in 1..=5 {
            let item =
                insert_test_item_at(&db.handle, lib.clone(), &format!("/v/fill{i}.mkv")).await;
            insert_tech_info(&db.handle, &pool, item.clone(), 125.0).await;
            fill_tasks.push(TrickplayTask {
                item_id: item,
                library_id: lib.clone(),
                path: PathBuf::from(format!("/v/fill{i}.mkv")),
                mtime: 100,
            });
        }
        // Distinct path — `insert_test_item_at` would collide with the fills.
        let ondemand_item = insert_test_item_at(&db.handle, lib.clone(), "/v/ondemand.mkv").await;
        insert_tech_info(&db.handle, &pool, ondemand_item.clone(), 125.0).await;

        // A runner that blocks until released — keeps one task in flight so
        // the bounded channel (4 × max_concurrent = 4) stays saturated.
        let gate = Arc::new(tokio::sync::Semaphore::new(0));
        struct GatedRunner {
            gate: Arc<tokio::sync::Semaphore>,
        }
        #[async_trait]
        impl TrickplayRunner for GatedRunner {
            async fn generate_sprite(
                &self,
                _input: &Path,
                _output: &Path,
                _tile_rows: u32,
            ) -> Result<bool, mariner_media::trickplay::TrickplayError> {
                let _permit = self.gate.acquire().await.map_err(|_| {
                    mariner_media::trickplay::TrickplayError::SpawnError("closed".into())
                })?;
                Ok(false)
            }
            fn uses_hwaccel(&self) -> bool {
                false
            }
        }

        let cache = TempDir::new().expect("tempdir");
        let svc = TrickplayService::new(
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
        let tp = svc.clone().spawn_pool();
        let svc = svc.with_pool(tp.clone());

        // 1 in-flight + 4 queued = channel saturated.
        tp.enqueue(fill_tasks).await;
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            if tp.status().queue_depth == 4 {
                break;
            }
            if tokio::time::Instant::now() > deadline {
                panic!("trickplay channel never saturated");
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }

        // The request path must return immediately — the 500 ms timeout
        // fires if generate_on_demand awaited the full channel (the bug).
        tokio::time::timeout(
            std::time::Duration::from_millis(500),
            svc.generate_on_demand(ondemand_item.clone()),
        )
        .await
        .expect("generate_on_demand must not block on a saturated pool");

        // Release the gate: the spawned on-demand enqueue lands and the pool
        // drains, the on-demand item included.
        gate.add_permits(10);
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            if !tp.active(&lib) {
                break;
            }
            if tokio::time::Instant::now() > deadline {
                panic!("pool never drained after the gate release");
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    }

    #[tokio::test]
    async fn active_is_counter_derived_and_equalizes_after_drain() {
        // The busy gate for trickplay is counter-derived (enqueued > processed),
        // not run_active-derived — trickplay has no orchestrator hook (it is
        // fed on-demand and by the manual admin pass). While a task is in
        // flight the pool reports active; once it drains the counters equalize
        // and active() is false.
        let db = test_db().await;
        let pool = db.pool.clone();
        let lib = insert_test_library(&db.handle).await;
        let item = insert_test_item(&db.handle, lib.clone()).await;
        insert_tech_info(&db.handle, &pool, item.clone(), 125.0).await;

        // A runner that blocks until we release it, keeping the task in flight.
        let gate = Arc::new(tokio::sync::Semaphore::new(0));
        struct GatedRunner {
            gate: Arc<tokio::sync::Semaphore>,
        }
        #[async_trait]
        impl TrickplayRunner for GatedRunner {
            async fn generate_sprite(
                &self,
                _input: &Path,
                _output: &Path,
                _tile_rows: u32,
            ) -> Result<bool, mariner_media::trickplay::TrickplayError> {
                let _permit = self.gate.acquire().await.map_err(|_| {
                    mariner_media::trickplay::TrickplayError::SpawnError("closed".into())
                })?;
                Ok(false)
            }
            fn uses_hwaccel(&self) -> bool {
                false
            }
        }

        let cache = TempDir::new().expect("tempdir");
        let svc = TrickplayService::new(
            pool.clone(),
            Arc::new(GatedRunner { gate: gate.clone() }),
            cache.path().to_path_buf(),
            10,
            320,
            180,
            10,
            1,
            EventBus::new(),
        )
        .with_write_actor(db.handle.clone());
        let tp_pool = svc.spawn_pool();

        assert!(!tp_pool.active(&lib), "fresh pool is not active");

        tp_pool
            .enqueue(vec![TrickplayTask {
                item_id: item,
                library_id: lib.clone(),
                path: PathBuf::from("/v/test.mkv"),
                mtime: 100,
            }])
            .await;

        // Wait until the worker has picked the task up (blocked on the gate).
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            if tp_pool.active(&lib) {
                break;
            }
            if tokio::time::Instant::now() > deadline {
                panic!("task never became in-flight");
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert!(tp_pool.active(&lib), "in-flight task must report active");

        // Release — the task completes and the counters equalize.
        gate.add_permits(1);
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            if !tp_pool.active(&lib) {
                break;
            }
            if tokio::time::Instant::now() > deadline {
                panic!("pool never drained");
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert!(!tp_pool.active(&lib), "drained pool must not report active");
    }

    /// `try_enqueue` never blocks the caller and drops on a full channel —
    /// the guarantee that keeps on-demand requests and the admin sweep free
    /// of trickplay backpressure.
    #[tokio::test]
    async fn try_enqueue_drops_on_full_channel_without_blocking() {
        let db = test_db().await;
        let pool = db.pool.clone();
        let lib = insert_test_library(&db.handle).await;
        // Distinct items (paths are unique per library) so the per-item dedup
        // lets every fill through — the goal is a saturated channel.
        let mut items = Vec::new();
        for i in 1..=6 {
            let item = insert_test_item_at(&db.handle, lib.clone(), &format!("/v/t{i}.mkv")).await;
            insert_tech_info(&db.handle, &pool, item.clone(), 125.0).await;
            items.push(item);
        }

        // A runner that blocks until released — keeps a task in flight so the
        // bounded channel (4 × max_concurrent = 4) stays saturated.
        let gate = Arc::new(tokio::sync::Semaphore::new(0));
        struct GatedRunner {
            gate: Arc<tokio::sync::Semaphore>,
        }
        #[async_trait]
        impl TrickplayRunner for GatedRunner {
            async fn generate_sprite(
                &self,
                _input: &Path,
                _output: &Path,
                _tile_rows: u32,
            ) -> Result<bool, mariner_media::trickplay::TrickplayError> {
                let _permit = self.gate.acquire().await.map_err(|_| {
                    mariner_media::trickplay::TrickplayError::SpawnError("closed".into())
                })?;
                Ok(false)
            }
            fn uses_hwaccel(&self) -> bool {
                false
            }
        }

        let cache = TempDir::new().expect("tempdir");
        let svc = TrickplayService::new(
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
        let tp = svc.spawn_pool();
        let task = |n: usize| TrickplayTask {
            item_id: items[n - 1].clone(),
            library_id: lib.clone(),
            path: PathBuf::from(format!("/v/t{n}.mkv")),
            mtime: 100 + n as i64,
        };

        // Fill the channel: the single worker picks one task (in-flight on the
        // gate), the other three queue. Wait until the worker has picked up.
        tp.enqueue(vec![task(1), task(2), task(3), task(4)]).await;
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            if tp.status().queue_depth == 3 {
                break; // 1 in flight + 3 queued = channel full
            }
            if tokio::time::Instant::now() > deadline {
                panic!("channel never filled");
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }

        // One more fits the last slot; the next one drops — and neither call
        // blocks (try_enqueue is synchronous).
        assert_eq!(tp.try_enqueue(vec![task(5)]), 1, "last free slot accepts");
        assert_eq!(tp.try_enqueue(vec![task(6)]), 0, "full channel drops");
        assert_eq!(
            tp.status().queue_depth,
            4,
            "dropped task must not inflate queue depth"
        );

        // Release — everything drains and the pool equalizes.
        gate.add_permits(10);
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            if !tp.active(&lib) {
                break;
            }
            if tokio::time::Instant::now() > deadline {
                panic!("pool never drained");
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    }

    /// The politeness gate parks background generation while playback is
    /// active and resumes it (the same held task) once playback ends.
    #[tokio::test]
    async fn politeness_defers_generation_while_playback_active() {
        let db = test_db().await;
        let pool = db.pool.clone();
        let lib = insert_test_library(&db.handle).await;
        let item = insert_test_item(&db.handle, lib.clone()).await;
        insert_tech_info(&db.handle, &pool, item.clone(), 125.0).await;

        let calls = Arc::new(AtomicU64::new(0));
        struct CountingRunner {
            calls: Arc<AtomicU64>,
        }
        #[async_trait]
        impl TrickplayRunner for CountingRunner {
            async fn generate_sprite(
                &self,
                _input: &Path,
                _output: &Path,
                _tile_rows: u32,
            ) -> Result<bool, mariner_media::trickplay::TrickplayError> {
                self.calls.fetch_add(1, Ordering::SeqCst);
                Ok(false)
            }
            fn uses_hwaccel(&self) -> bool {
                false
            }
        }

        let paused = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let cache = TempDir::new().expect("tempdir");
        let svc = TrickplayService::new(
            pool.clone(),
            Arc::new(CountingRunner {
                calls: calls.clone(),
            }),
            cache.path().to_path_buf(),
            10,
            320,
            180,
            10,
            1,
            EventBus::new(),
        );
        let tp = svc.spawn_pool();
        let gate_paused = paused.clone();
        tp.set_politeness(Arc::new(move |_item_id| gate_paused.load(Ordering::SeqCst)));

        tp.enqueue(vec![TrickplayTask {
            item_id: item,
            library_id: lib.clone(),
            path: PathBuf::from("/v/test.mkv"),
            mtime: 100,
        }])
        .await;

        // While "playback" is active the worker parks — the runner must not
        // be called even though the task is held.
        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
        assert_eq!(
            calls.load(Ordering::SeqCst),
            0,
            "politeness-parked worker must not start generation"
        );
        assert!(
            tp.active(&lib),
            "the held task still counts as in-flight (busy gate stays true)"
        );

        // Playback ends → the same task is generated.
        paused.store(false, Ordering::SeqCst);
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            if calls.load(Ordering::SeqCst) > 0 {
                break;
            }
            if tokio::time::Instant::now() > deadline {
                panic!("generation never resumed after playback ended");
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    }

    /// Item-aware politeness: the item being WATCHED generates even while
    /// playback is live — only other items' generation defers (the gate is
    /// per-item, not global). Two workers: one parks on the deferred item
    /// (a parked task holds its worker), the other runs the watched item.
    #[tokio::test]
    async fn politeness_runs_the_watched_item_during_playback() {
        let db = test_db().await;
        let pool = db.pool.clone();
        let lib = insert_test_library(&db.handle).await;
        let watched = insert_test_item_at(&db.handle, lib.clone(), "/v/watched.mkv").await;
        let other = insert_test_item_at(&db.handle, lib.clone(), "/v/other.mkv").await;
        insert_tech_info(&db.handle, &pool, watched.clone(), 125.0).await;
        insert_tech_info(&db.handle, &pool, other.clone(), 125.0).await;

        let calls = Arc::new(AtomicU64::new(0));
        struct CountingRunner {
            calls: Arc<AtomicU64>,
        }
        #[async_trait]
        impl TrickplayRunner for CountingRunner {
            async fn generate_sprite(
                &self,
                _input: &Path,
                _output: &Path,
                _tile_rows: u32,
            ) -> Result<bool, mariner_media::trickplay::TrickplayError> {
                self.calls.fetch_add(1, Ordering::SeqCst);
                Ok(false)
            }
            fn uses_hwaccel(&self) -> bool {
                false
            }
        }

        let cache = TempDir::new().expect("tempdir");
        let svc = TrickplayService::new(
            pool.clone(),
            Arc::new(CountingRunner {
                calls: calls.clone(),
            }),
            cache.path().to_path_buf(),
            10,
            320,
            180,
            10,
            2,
            EventBus::new(),
        );
        let tp = svc.spawn_pool();
        // "Playback" of `watched` is live: the gate defers every item EXCEPT
        // the watched one.
        let watched_for_gate = watched.clone();
        tp.set_politeness(Arc::new(move |item_id| item_id != watched_for_gate));

        // The non-watched item defers…
        tp.enqueue(vec![TrickplayTask {
            item_id: other.clone(),
            library_id: lib.clone(),
            path: PathBuf::from("/v/other.mkv"),
            mtime: 100,
        }])
        .await;
        // …while the watched item must run promptly, mid-playback.
        tp.enqueue(vec![TrickplayTask {
            item_id: watched.clone(),
            library_id: lib.clone(),
            path: PathBuf::from("/v/watched.mkv"),
            mtime: 100,
        }])
        .await;

        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            if calls.load(Ordering::SeqCst) > 0 {
                break;
            }
            if tokio::time::Instant::now() > deadline {
                panic!("watched item's generation never ran during playback");
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        // The deferred task must not sneak in behind the watched one.
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        assert_eq!(
            calls.load(Ordering::SeqCst),
            1,
            "only the watched item may generate during its playback"
        );
        assert!(
            tp.active(&lib),
            "the deferred task still counts as in-flight"
        );
    }

    /// Dedup: an item with a task already queued or in flight is never
    /// enqueued again — repeated on-demand 404s (and the UI's retry polls)
    /// must not pile up duplicate full-file decodes. The slot frees when the
    /// task completes, so a later trigger can retry.
    #[tokio::test]
    async fn enqueue_dedups_an_item_already_queued_or_in_flight() {
        let db = test_db().await;
        let pool = db.pool.clone();
        let lib = insert_test_library(&db.handle).await;
        let item = insert_test_item(&db.handle, lib.clone()).await;
        insert_tech_info(&db.handle, &pool, item.clone(), 125.0).await;

        // Gate keeps the first task in flight so the dedup checks below are
        // deterministic (the slot is provably occupied).
        let gate = Arc::new(tokio::sync::Semaphore::new(0));
        let calls = Arc::new(AtomicU64::new(0));
        struct GatedCountingRunner {
            calls: Arc<AtomicU64>,
            gate: Arc<tokio::sync::Semaphore>,
        }
        #[async_trait]
        impl TrickplayRunner for GatedCountingRunner {
            async fn generate_sprite(
                &self,
                _input: &Path,
                _output: &Path,
                _tile_rows: u32,
            ) -> Result<bool, mariner_media::trickplay::TrickplayError> {
                self.calls.fetch_add(1, Ordering::SeqCst);
                let _permit = self.gate.acquire().await.map_err(|_| {
                    mariner_media::trickplay::TrickplayError::SpawnError("closed".into())
                })?;
                Ok(false)
            }
            fn uses_hwaccel(&self) -> bool {
                false
            }
        }

        let cache = TempDir::new().expect("tempdir");
        let svc = TrickplayService::new(
            pool.clone(),
            Arc::new(GatedCountingRunner {
                calls: calls.clone(),
                gate: gate.clone(),
            }),
            cache.path().to_path_buf(),
            10,
            320,
            180,
            10,
            1,
            EventBus::new(),
        );
        let tp = svc.spawn_pool();
        let task = || TrickplayTask {
            item_id: item.clone(),
            library_id: lib.clone(),
            path: PathBuf::from("/v/dedup.mkv"),
            mtime: 100,
        };

        // Wait until the first task is in flight (runner invoked, gate held).
        tp.enqueue(vec![task()]).await;
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            if calls.load(Ordering::SeqCst) > 0 {
                break;
            }
            if tokio::time::Instant::now() > deadline {
                panic!("first generation never started");
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }

        // Two more triggers for the same, still-in-flight item: both deduped.
        tp.enqueue(vec![task()]).await;
        assert_eq!(
            tp.try_enqueue(vec![task()]),
            0,
            "already queued/in-flight item must be deduped"
        );

        // Release the first task: exactly one generation ran.
        gate.add_permits(1);
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            if !tp.active(&lib) {
                break;
            }
            if tokio::time::Instant::now() > deadline {
                panic!("pool never drained");
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert_eq!(
            calls.load(Ordering::SeqCst),
            1,
            "duplicate triggers must not pile up full-file decodes"
        );

        // The slot freed on completion: a later trigger runs again.
        tp.enqueue(vec![task()]).await;
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            if calls.load(Ordering::SeqCst) > 1 {
                break;
            }
            if tokio::time::Instant::now() > deadline {
                panic!("re-enqueue after completion never ran");
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    }

    /// The admin "generate now" pass: the DB is the queue (probed items
    /// missing a fresh sprite), and the enqueue rides the shared pool
    /// non-blockingly.
    #[tokio::test]
    async fn generate_pending_enqueues_probed_items_missing_sprites() {
        let db = test_db().await;
        let pool = db.pool.clone();
        let lib = insert_test_library(&db.handle).await;
        let item = insert_test_item(&db.handle, lib.clone()).await;
        insert_tech_info(&db.handle, &pool, item.clone(), 125.0).await;

        let cache = TempDir::new().expect("tempdir");
        let svc = make_service(pool.clone(), &cache).with_write_actor(db.handle.clone());
        let tp = svc.clone().spawn_pool();
        let svc = svc.with_pool(tp.clone());

        let report = svc
            .generate_pending(None, 100)
            .await
            .expect("generate_pending should succeed");
        assert_eq!(report.total_pending, 1, "one probed item missing a sprite");
        assert_eq!(report.enqueued, 1);
        assert_eq!(report.dropped, 0);
        assert!(tp.active(&lib), "enqueued task is in flight");

        // A second pass sees nothing pending once the sprite exists.
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            if !tp.active(&lib) {
                break;
            }
            if tokio::time::Instant::now() > deadline {
                panic!("pool never drained");
            }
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
