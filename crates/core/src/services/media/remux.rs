//! mkv→fMP4 remux (Direct Stream) capability.
//!
//! One business capability: when the browser can play a source's **codecs**
//! but not its **container** (e.g. h264/aac in matroska), remux the file into
//! a fragmented MP4 with `-c copy` — no re-encode — cache it on disk, and
//! serve it to the browser.
//!
//! The remux is a pure function of the source file and the playhead: the cache
//! key is `(item_id, mtime, size, start_seconds)`
//! (`<cache_dir>/<item_id>/<mtime>-<size>-<start_seconds>.mp4`), so a changed
//! file produces a fresh key and a resume-anchored job is a distinct cache
//! entry from a full play (WI-5 v2 — the agreed contract: `start_seconds`
//! anchors the job via ffmpeg fast input seek so playback starts at the
//! resume/far-seek target with no catch-up block). TTL cleanup is the
//! second-line eviction that bounds disk growth (a remuxed fMP4 is ~1× the
//! source size).
//!
//! Concurrency: a semaphore bounds parallel ffmpeg processes
//! `remux.max_concurrent`); an in-flight map dedupes concurrent first-requests
//! for the same target so two tabs on the same movie don't remux twice. A job
//! spawns as a background task and returns a [`GrowingRemux`] handle
//! immediately — the route streams the partial file while it writes and flips
//! to Range serving once a `.done` marker appears (the completion signal the
//! player polls). A new anchored request for the same item with a different
//! target cancels the in-flight job (the re-anchor half of the v2 contract);
//! a closed player does NOT cancel its job — it finishes and becomes a
//! rewatch cache-hit (the hybrid half).
//!
//! Layer notes: the runner is injectable so tests substitute a stub without
//! ffmpeg on `PATH` (the `TranscodeRunner`/`ProbeRunner` pattern). All file I/O
//! is async. The ffmpeg subprocess writes a file (not a pipe), and
//! stderr is captured for error reporting.

use crate::ItemId;
#[cfg(test)]
use async_trait::async_trait;
pub use mariner_media::remux::{FfmpegRemuxRunner, RemuxRunError, RemuxRunner};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use thiserror::Error;
use tokio::io::AsyncReadExt;
use tokio::sync::{Mutex, Notify, Semaphore};
use tokio_util::sync::CancellationToken;

// ---------------------------------------------------------------------------
// Error types
// ---------------------------------------------------------------------------

/// Errors from the remux service layer (wraps runner + fs errors).
#[derive(Error, Debug)]
#[non_exhaustive]
pub enum RemuxError {
    /// A filesystem operation failed (create dir, read dir, remove file).
    #[error("remux io error: {0}")]
    Io(String),

    /// The ffmpeg remux subprocess failed.
    #[error(transparent)]
    Runner(#[from] RemuxRunError),

    /// The process is shutting down and must not start another remux.
    #[error("the server is shutting down")]
    ShuttingDown,
}

// ---------------------------------------------------------------------------
// RemuxService
// ---------------------------------------------------------------------------

/// Default remux cache TTL used by [`RemuxService::new`] before config is
/// wired (mirrors the `remux.ttl_seconds` config default).
const DEFAULT_REMUX_TTL_SECONDS: u64 = 604_800;

/// The completion marker's extension: `<cache file>.mp4.done`. Its existence
/// next to the fMP4 is what flips the serving mode from "growing" (chunked
/// stream) to "finalized" (Range-able) — the player polls HEAD for it.
const DONE_MARKER_SUFFIX: &str = ".done";

/// The failure tombstone's extension: `<cache file>.mp4.failed`. Written when
/// a remux job exits with an error (NOT a re-anchor cancellation); its
/// existence routes subsequent requests to the transcode fallback instead of
/// spawning a doomed job every time. Swept by the same TTL cleanup pass.
const FAILED_MARKER_SUFFIX: &str = ".failed";

/// The mkv→fMP4 remux capability.
///
/// Owns the on-disk cache (`<cache_dir>/<item_id>/<mtime>-<size>-<start>.mp4`
/// plus a `.done` marker), the concurrency bounds (semaphore + per-target
/// in-flight dedup), the cancellation handles (re-anchor), and the TTL
/// cleanup pass.
#[derive(Clone)]
pub struct RemuxService {
    cache_dir: PathBuf,
    runner: Arc<dyn RemuxRunner>,
    semaphore: Arc<Semaphore>,
    ttl: Duration,
    /// Targets currently being remuxed — a concurrent request for the same
    /// target gets a [`GrowingRemux`] handle for the same file instead of
    /// starting a second ffmpeg. The handle also carries the cancellation
    /// token a re-anchor fires.
    in_flight: Arc<Mutex<HashMap<PathBuf, Arc<InFlightRemux>>>>,
    /// Root shutdown signal + task registry (R1). Each job's token is a child
    /// of the root token, so shutdown cancels every in-flight remux and the
    /// coordinator awaits their run tasks.
    shutdown: Option<crate::shutdown::ShutdownCoordinator>,
}

/// The state of an in-flight remux run: the completion signal (notify fires
/// on EVERY exit path — the dedup waiters' wake-up), the outcome flags (the
/// route's growing-stream reader polls them), and the cancellation handle
/// (a re-anchor kills the previous job).
struct InFlightRemux {
    notify: Arc<Notify>,
    exited: Arc<AtomicBool>,
    success: Arc<AtomicBool>,
    cancel: CancellationToken,
    /// When the job was claimed — the admin diagnostics view's "started"
    /// stamp (a remux has no finer activity signal). Nothing in the lifecycle
    /// reads it.
    started_at: Instant,
}

impl InFlightRemux {
    fn new(cancel: CancellationToken) -> Self {
        Self {
            notify: Arc::new(Notify::new()),
            exited: Arc::new(AtomicBool::new(false)),
            success: Arc::new(AtomicBool::new(false)),
            cancel,
            started_at: Instant::now(),
        }
    }

    /// A token that fires when this job is cancelled directly (a re-anchor)
    /// or when the root shutdown signal fires.
    fn job_cancel_token(
        shutdown: Option<&crate::shutdown::ShutdownCoordinator>,
    ) -> CancellationToken {
        match shutdown {
            Some(coordinator) => coordinator.token().child_token(),
            None => CancellationToken::new(),
        }
    }
}

/// The identity components decoded back out of a remux cache path —
/// `<cache_dir>/<item_id>/<mtime_secs>-<size>-<start_seconds>.mp4`.
#[derive(Debug, Clone, PartialEq)]
struct RemuxKey {
    item_id: ItemId,
    mtime_secs: i64,
    size: u64,
    start_seconds: f64,
}

/// A read-only snapshot of one in-flight remux job — the admin diagnostics
/// view's remux input. Carries the cache key's identity (item, source
/// revision, anchor) instead of the on-disk path.
#[derive(Debug, Clone, PartialEq)]
pub struct RemuxJobSnapshot {
    /// The item being remuxed (the cache key's item component).
    pub item_id: ItemId,
    /// The source length in bytes (the cache key's identity component).
    pub source_size: u64,
    /// The source modification time in seconds since the Unix epoch (the
    /// cache key's identity component — the key is second-resolution).
    pub source_mtime_unix_secs: i64,
    /// The playback anchor the job fast-seeks to (seconds).
    pub start_seconds: f64,
    /// Whether the job has exited (success or failure). An exited job is
    /// normally removed from the map in the same step; this covers the
    /// settling window.
    pub exited: bool,
    /// Whether the job exited successfully (a `.done` marker was written).
    pub succeeded: bool,
    /// When the job was claimed.
    pub started_at: Instant,
}

/// What a request for a remux target resolved to.
#[derive(Debug)]
pub enum RemuxTarget {
    /// The fMP4 is complete on disk (file + `.done` marker) — serve it
    /// through Range with a real Content-Length.
    Complete { path: PathBuf },
    /// A job is running (or was just spawned) — the route streams the
    /// growing file until the job exits.
    Growing { handle: GrowingRemux },
}

/// A running remux job, as seen by the route's growing-file stream.
#[derive(Debug, Clone)]
pub struct GrowingRemux {
    /// The partial fMP4 path (may not exist for the first ~100 ms after
    /// spawn — the stream waits for it).
    pub path: PathBuf,
    exited: Arc<AtomicBool>,
    success: Arc<AtomicBool>,
}

impl GrowingRemux {
    /// Whether the job has exited (success or failure) — after this, no more
    /// bytes will be written to `path` (on failure the partial is removed).
    pub fn exited(&self) -> bool {
        self.exited.load(Ordering::Acquire)
    }

    /// Whether the job exited successfully (a `.done` marker was written).
    pub fn succeeded(&self) -> bool {
        self.success.load(Ordering::Acquire)
    }

    /// Stream the growing file's bytes as the job writes them.
    ///
    /// The returned stream reads whatever exists and, at the current EOF,
    /// waits for the job to write more (or exit) instead of ending — the
    /// stream-then-finalize contract (WI-5 v2). It ends when the job exits:
    /// cleanly on success (all bytes were flushed), or with an `io::Error`
    /// item on failure so the client's media element surfaces the retry
    /// overlay instead of a silent stall. HTTP-agnostic (— no HTTP
    /// types in core); the API layer wraps it in a response body.
    pub fn into_stream(
        self,
    ) -> impl futures_util::Stream<Item = Result<Vec<u8>, std::io::Error>> + Send + 'static {
        let (tx, rx) = tokio::sync::mpsc::channel::<Result<Vec<u8>, std::io::Error>>(8);
        let path = self.path.clone();
        tokio::spawn(async move {
            // The job writes the fMP4 header within ~100 ms of spawning — wait
            // for the file (bounded by the job's own lifetime: on failure the
            // partial is removed and the job exits).
            let mut file = loop {
                match tokio::fs::File::open(&path).await {
                    Ok(f) => break f,
                    Err(_) if self.exited() => return,
                    Err(_) => tokio::time::sleep(REMUX_GROW_POLL).await,
                }
            };

            let mut buf = vec![0u8; REMUX_GROW_CHUNK];
            loop {
                let n = match file.read(&mut buf).await {
                    Ok(n) => n,
                    Err(_) => return,
                };
                if n == 0 {
                    // Current EOF. Regular-file reads re-check the size, so a
                    // still-growing file yields more bytes on the next read —
                    // only the job's exit ends the stream.
                    if self.exited() {
                        if !self.succeeded() {
                            let _ = tx.send(Err(std::io::Error::other("remux failed"))).await;
                        }
                        return;
                    }
                    // While idling at EOF, a client disconnect is only
                    // observable when we send — select on `tx.closed` so a
                    // dropped receiver (disconnected client) frees the reader
                    // task and its fd immediately instead of at job exit.
                    tokio::select! {
                        _ = tx.closed() => return,
                        _ = tokio::time::sleep(REMUX_GROW_POLL) => {}
                    }
                    continue;
                }
                if tx.send(Ok(buf[..n].to_vec())).await.is_err() {
                    return; // consumer dropped (client disconnected)
                }
            }
        });
        GrowingRemuxStream { rx }
    }
}

/// The growing-file stream's EOF poll cadence. The remux outpaces playback
/// 50–200×, so a 250 ms poll is far finer than the playback bitrate needs.
const REMUX_GROW_POLL: Duration = Duration::from_millis(250);
/// Chunk size for the growing-file stream.
const REMUX_GROW_CHUNK: usize = 64 * 1024;
/// How many finalized anchors to keep per item (M4 — bounds the anchor-keyed
/// cache's worst-case disk footprint).
const MAX_REMUX_ANCHORS_PER_ITEM: usize = 3;
/// How long a `.failed` tombstone lives before the item retries the remux
/// (L6 — a transient failure must not route to transcode for the whole TTL).
const RETRY_FAILED_AFTER: Duration = Duration::from_secs(3600);

/// The receiver half of [`GrowingRemux::into_stream`] — a thin wrapper so the
/// spawned task owns all the file I/O and the poll loop (: no blocking
/// in the poll path).
struct GrowingRemuxStream {
    rx: tokio::sync::mpsc::Receiver<Result<Vec<u8>, std::io::Error>>,
}

impl futures_util::Stream for GrowingRemuxStream {
    type Item = Result<Vec<u8>, std::io::Error>;

    fn poll_next(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        self.rx.poll_recv(cx)
    }
}

impl RemuxService {
    /// Create a remux service with the default ffmpeg runner.
    ///
    /// `max_concurrent` bounds parallel remux subprocesses (config
    /// `remux.max_concurrent`); `ttl_seconds` bounds cached-file age (config
    /// `remux.ttl_seconds`, enforced by the background cleanup task).
    pub fn new(cache_dir: PathBuf, max_concurrent: usize, ttl_seconds: u64) -> Self {
        Self::with_runner(
            Arc::new(FfmpegRemuxRunner::new()),
            cache_dir,
            max_concurrent,
            ttl_seconds,
        )
    }

    /// Create a remux service with an injected runner (tests use a stub).
    pub fn with_runner(
        runner: Arc<dyn RemuxRunner>,
        cache_dir: PathBuf,
        max_concurrent: usize,
        ttl_seconds: u64,
    ) -> Self {
        Self {
            cache_dir,
            runner,
            semaphore: Arc::new(Semaphore::new(max_concurrent.max(1))),
            ttl: Duration::from_secs(if ttl_seconds == 0 {
                DEFAULT_REMUX_TTL_SECONDS
            } else {
                ttl_seconds
            }),
            in_flight: Arc::new(Mutex::new(HashMap::new())),
            shutdown: None,
        }
    }

    /// Attach the root shutdown coordinator (R1): in-flight remuxes are
    /// cancelled and their run tasks awaited at shutdown.
    pub fn with_shutdown(mut self, coordinator: crate::shutdown::ShutdownCoordinator) -> Self {
        self.shutdown = Some(coordinator);
        self
    }

    /// Access the cache directory (for the storage page / cleanup task).
    pub fn cache_dir(&self) -> &Path {
        &self.cache_dir
    }

    /// Access the TTL (for the background cleanup task).
    pub fn ttl(&self) -> Duration {
        self.ttl
    }

    /// How long a `.failed` tombstone lives before the item retries — the
    /// same cadence [`Self::cleanup_expired`] applies at runtime, exposed so
    /// startup reconciliation cannot drift from it.
    pub fn retry_after(&self) -> Duration {
        RETRY_FAILED_AFTER
    }

    /// The cached fMP4 path for an item+source+anchor identity — pure path
    /// math, no I/O. The mtime+size key means a changed source file gets a
    /// fresh path; the anchor (WI-5 v2) means a resume at 42 s and a full
    /// play from 0 are distinct cache entries.
    pub fn remux_path(
        &self,
        item_id: &ItemId,
        size: u64,
        mtime_secs: i64,
        start_seconds: f64,
    ) -> PathBuf {
        self.cache_dir
            .join(item_id.to_string())
            .join(format!("{mtime_secs}-{size}-{start_seconds:.3}.mp4"))
    }

    /// Decode a remux cache path back into its identity components.
    ///
    /// The inverse of [`Self::remux_path`] for the diagnostics view: the
    /// in-flight map is keyed by target path, so reporting an item and
    /// source revision means reading the key back. `None` for anything that
    /// is not a path this service minted (defensive — never fabricate an id).
    fn remux_key_from_path(cache_dir: &Path, target: &Path) -> Option<RemuxKey> {
        let relative = target.strip_prefix(cache_dir).ok()?;
        let mut components = relative.components();
        let item = components.next()?.as_os_str().to_str()?;
        let file = components.next()?.as_os_str().to_str()?;
        if components.next().is_some() {
            return None;
        }
        let stem = file.strip_suffix(".mp4")?;
        let mut fields = stem.splitn(3, '-');
        let mtime_secs = fields.next()?.parse().ok()?;
        let size = fields.next()?.parse().ok()?;
        let start_seconds = fields.next()?.parse().ok()?;
        Some(RemuxKey {
            item_id: ItemId::parse_str(item).ok()?,
            mtime_secs,
            size,
            start_seconds,
        })
    }

    /// The `.done` marker path for a cache file (its existence flips the
    /// serving mode from growing to finalized).
    pub fn done_marker_for(target: &Path) -> PathBuf {
        let mut marker = target.as_os_str().to_owned();
        marker.push(DONE_MARKER_SUFFIX);
        PathBuf::from(marker)
    }

    /// The `.failed` tombstone path for a cache file — written when a remux
    /// job exits with an error, so the decision layer can fall back to
    /// transcode instead of re-spawning a doomed job on every request.
    pub fn failed_marker_for(target: &Path) -> PathBuf {
        let mut marker = target.as_os_str().to_owned();
        marker.push(FAILED_MARKER_SUFFIX);
        PathBuf::from(marker)
    }

    /// Whether a target is complete on disk: the fMP4 AND its `.done` marker
    /// exist. A file without a marker is either a growing job or a stale
    /// partial — never served as finalized.
    pub async fn is_complete(&self, target: &Path) -> bool {
        if !file_exists(target).await {
            return false;
        }
        file_exists(&Self::done_marker_for(target)).await
    }

    /// Whether a target's last remux attempt failed (a `.failed` tombstone
    /// exists). The decision layer routes such targets to the transcode
    /// fallback; the tombstone is swept by the TTL cleanup (and, on a shorter
    /// cadence, by [`Self::cleanup_expired`] so a transient failure retries).
    pub async fn is_failed(&self, target: &Path) -> bool {
        file_exists(&Self::failed_marker_for(target)).await
    }

    /// A stream handle for an already-running job on `target`, or `None` when
    /// nothing is in flight. The guest share path uses this to SHARE a job a
    /// privileged user started — never to spawn one (may_build = false).
    pub async fn in_flight_handle(&self, target: &Path) -> Option<GrowingRemux> {
        let entry = self.in_flight.lock().await.get(target).cloned()?;
        Some(growing_handle(target.to_path_buf(), &entry))
    }

    /// Read-only snapshots of every in-flight remux job — the admin
    /// active-session diagnostics view's remux input.
    ///
    /// One map lock pass copies the handles, then each cache-key path is
    /// decoded back into `(item, source revision, anchor)`. The on-disk path
    /// never escapes the service, and nothing here allocates on a serving
    /// path. Malformed keys (impossible from [`Self::remux_path`]) are
    /// skipped rather than reported with a fabricated id.
    pub async fn in_flight_snapshots(&self) -> Vec<RemuxJobSnapshot> {
        let entries: Vec<(PathBuf, Arc<InFlightRemux>)> = {
            let map = self.in_flight.lock().await;
            map.iter()
                .map(|(path, entry)| (path.clone(), entry.clone()))
                .collect()
        };
        entries
            .into_iter()
            .filter_map(|(path, entry)| {
                let key = Self::remux_key_from_path(&self.cache_dir, &path)?;
                Some(RemuxJobSnapshot {
                    item_id: key.item_id,
                    source_size: key.size,
                    source_mtime_unix_secs: key.mtime_secs,
                    start_seconds: key.start_seconds,
                    exited: entry.exited.load(Ordering::Acquire),
                    succeeded: entry.success.load(Ordering::Acquire),
                    started_at: entry.started_at,
                })
            })
            .collect()
    }

    /// Test-only seam: register an in-flight remux job so the admin
    /// diagnostics tests can exercise the view without ffmpeg. Never present
    /// in a production build.
    #[cfg(any(test, feature = "test-utils"))]
    pub async fn register_test_in_flight(
        &self,
        item_id: ItemId,
        size: u64,
        mtime_secs: i64,
        start_seconds: f64,
    ) {
        let target = self.remux_path(&item_id, size, mtime_secs, start_seconds);
        self.in_flight.lock().await.insert(
            target,
            Arc::new(InFlightRemux::new(CancellationToken::new())),
        );
    }

    /// Ensure a remux exists for `source` anchored at `start_seconds`.
    ///
    /// Returns [`RemuxTarget::Complete`] when the file is already on disk
    /// (the common case — every play after the first is an instant cache
    /// hit), or [`RemuxTarget::Growing`] with a running job otherwise.
    ///
    /// This never blocks on the job: a first play spawns the remux as a
    /// background task and returns the growing handle immediately, so the
    /// route can start streaming the partial file within ~1–2 s (the
    /// stream-then-finalize contract, WI-5 v2). Concurrent requests for the
    /// same target share the job; a stale partial (file, no marker, no job —
    /// e.g. a crashed process) is deleted and re-run.
    pub async fn ensure_remuxed(
        &self,
        item_id: &ItemId,
        source: &Path,
        size: u64,
        mtime_secs: i64,
        start_seconds: f64,
    ) -> Result<RemuxTarget, RemuxError> {
        // Refuse new work once the root shutdown has begun — the run task
        // would be rejected by the coordinator after its entry was claimed.
        if self
            .shutdown
            .as_ref()
            .is_some_and(crate::shutdown::ShutdownCoordinator::is_shutting_down)
        {
            return Err(RemuxError::ShuttingDown);
        }
        let target = self.remux_path(item_id, size, mtime_secs, start_seconds);

        // Complete on disk — the common path.
        if self.is_complete(&target).await {
            return Ok(RemuxTarget::Complete { path: target });
        }

        // A job is already running for this exact target — share it.
        let existing = self.in_flight.lock().await.get(&target).cloned();
        if let Some(entry) = existing {
            return Ok(RemuxTarget::Growing {
                handle: growing_handle(target, &entry),
            });
        }

        // A file with no marker and no job is a stale partial (crashed
        // process) — never stream or serve it.
        if file_exists(&target).await {
            tracing::info!(
                path = %target.display(),
                "removing stale partial (no in-flight job, no completion marker)"
            );
            let _ = tokio::fs::remove_file(&target).await;
            let _ = tokio::fs::remove_file(Self::done_marker_for(&target)).await;
            let _ = tokio::fs::remove_file(Self::failed_marker_for(&target)).await;
        }

        let permit = self
            .semaphore
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| RemuxError::Io("remux semaphore closed".into()))?;

        // Leader: claim the run atomically — two requests that both passed the
        // earlier checks must not both run; the loser shares the winner's entry.
        // (The pre-claim complete/in-flight re-check is deliberately absent:
        // the claim itself and the post-claim check below cover those races.)
        let entry = {
            let mut map = self.in_flight.lock().await;
            match map.get(&target) {
                Some(existing) => {
                    return Ok(RemuxTarget::Growing {
                        handle: growing_handle(target, existing),
                    });
                }
                None => {
                    let entry = Arc::new(InFlightRemux::new(InFlightRemux::job_cancel_token(
                        self.shutdown.as_ref(),
                    )));
                    map.insert(target.clone(), entry.clone());
                    entry
                }
            }
        };

        // Final TOCTOU close: a leader that completed between the recheck and
        // the claim has produced the file and removed its entry — claiming the
        // run now would duplicate the work. Withdraw and serve the completed
        // file instead.
        if self.is_complete(&target).await {
            let mut map = self.in_flight.lock().await;
            if map
                .get(&target)
                .is_some_and(|existing| Arc::ptr_eq(&existing.notify, &entry.notify))
            {
                map.remove(&target);
            }
            return Ok(RemuxTarget::Complete { path: target });
        }

        // Re-anchor contract (WI-5 v2): a new anchored job for the same item
        // cancels any in-flight job at a different anchor — the previous
        // session's file is dead weight and its stream must stop. Same-target
        // requests are excluded (they share this entry).
        self.cancel_prior_for_item(item_id, &target).await;

        let handle = growing_handle(target.clone(), &entry);
        let service = self.clone();
        let source = source.to_path_buf();
        let task = async move {
            service
                .run_remux(source, target, start_seconds, entry, permit)
                .await;
        };
        match &self.shutdown {
            Some(coordinator) => coordinator.spawn("remux", task),
            None => {
                tokio::spawn(task);
            }
        }

        Ok(RemuxTarget::Growing { handle })
    }

    /// Cancel every in-flight remux job for `item_id` whose target differs
    /// from `except_target`. The cancelled jobs kill ffmpeg and remove their
    /// partials on exit (the re-anchor half of the v2 contract — "data
    /// destroyed" when the user seeks away mid-growth).
    async fn cancel_prior_for_item(&self, item_id: &ItemId, except_target: &Path) {
        let prefix = self.cache_dir.join(item_id.to_string());
        let cancels: Vec<CancellationToken> = {
            let map = self.in_flight.lock().await;
            map.iter()
                .filter(|(path, _)| path.starts_with(&prefix) && path.as_path() != except_target)
                .map(|(_, entry)| entry.cancel.clone())
                .collect()
        };
        for cancel in cancels {
            cancel.cancel();
        }
    }

    /// Run the remux subprocess in the background, then settle the target:
    /// write the `.done` marker on success, remove the partial on failure,
    /// flag the outcome for the growing stream, and wake the dedup waiters.
    async fn run_remux(
        &self,
        source: PathBuf,
        target: PathBuf,
        start_seconds: f64,
        entry: Arc<InFlightRemux>,
        permit: tokio::sync::OwnedSemaphorePermit,
    ) {
        if let Some(parent) = target.parent() {
            if let Err(e) = tokio::fs::create_dir_all(parent).await {
                tracing::error!(
                    path = %parent.display(),
                    error = %e,
                    "failed to create remux dir"
                );
                self.settle_remux_run(
                    &target,
                    &entry,
                    Err(RemuxError::Io(format!(
                        "failed to create remux dir {}: {e}",
                        parent.display()
                    ))),
                )
                .await;
                drop(permit);
                return;
            }
        }
        let result = self
            .runner
            .remux(&source, &target, start_seconds, entry.cancel.clone())
            .await;
        self.settle_remux_run(&target, &entry, result.map_err(RemuxError::from))
            .await;
        drop(permit);
    }

    /// Write the completion marker (success) or remove the partial (failure),
    /// flag the outcome, then wake the dedup waiters and drop the in-flight
    /// entry — on every exit path, so a leaked entry can never strand a
    /// future request on a notify that never fires.
    async fn settle_remux_run(
        &self,
        target: &Path,
        entry: &InFlightRemux,
        result: Result<(), RemuxError>,
    ) {
        match &result {
            Ok(()) => {
                // The marker must exist only after ffmpeg has closed the
                // output — the growing stream uses it (via `exited`) to stop
                // cleanly instead of truncating.
                if let Err(e) = tokio::fs::write(Self::done_marker_for(target), b"").await {
                    tracing::error!(
                        path = %target.display(),
                        error = %e,
                        "failed to write remux completion marker"
                    );
                }
                entry.success.store(true, Ordering::Release);
            }
            Err(e) => {
                // A partial fMP4 on disk would look like a cache hit on the
                // next request — never leave one behind. A real failure (not
                // a re-anchor cancellation) also leaves a tombstone so the
                // decision layer falls back to transcode instead of spawning
                // a doomed job on every request.
                let _ = tokio::fs::remove_file(target).await;
                let _ = tokio::fs::remove_file(Self::done_marker_for(target)).await;
                match e {
                    RemuxError::Runner(RemuxRunError::Cancelled) => {
                        tracing::info!(path = %target.display(), "remux cancelled (re-anchor)")
                    }
                    _ => {
                        let _ = tokio::fs::write(Self::failed_marker_for(target), b"").await;
                        tracing::warn!(path = %target.display(), error = %e, "remux failed");
                    }
                }
            }
        }
        entry.exited.store(true, Ordering::Release);

        let mut map = self.in_flight.lock().await;
        // Identity-guarded removal: a re-anchor may have already removed this
        // entry (or a new run for the same target may have replaced it) — the
        // old run must never delete a successor's entry.
        if map
            .get(target)
            .is_some_and(|existing| Arc::ptr_eq(&existing.notify, &entry.notify))
        {
            map.remove(target);
        }
        entry.notify.notify_waiters();
    }

    /// Drop the in-flight map (R2 startup reconciliation).
    ///
    /// A restarted process cannot have a live remux: the old map died with the
    /// old process, so every on-disk partial without a `.done` marker is a
    /// crash leftover. Clearing the map before serving makes that explicit and
    /// guarantees no stale entry survives. Boot-only — clearing it while jobs
    /// run would orphan their handles. Returns the number of entries dropped.
    pub async fn reset_ephemeral_registry(&self) -> usize {
        let mut in_flight = self.in_flight.lock().await;
        let dropped = in_flight.len();
        in_flight.clear();
        dropped
    }

    /// Remove cached remux files older than the TTL, then prune the item dirs
    /// they emptied. Returns the number of files removed.
    ///
    /// Called periodically by the background cleanup task in the binary crate
    /// (same cadence pattern as the HLS cleanup loop). Never touches files
    /// under the configured TTL — a repeat play of a fresh cache hit stays
    /// instant. `.done` markers are plain files in the same dirs, so the same
    /// stale pass sweeps them.
    pub async fn cleanup_expired(&self) -> Result<u64, RemuxError> {
        let cutoff = SystemTime::now()
            .checked_sub(self.ttl)
            .unwrap_or(UNIX_EPOCH);
        // Failed tombstones retry on a much shorter cadence than the TTL: a
        // transient failure (disk full, momentary codec hiccup) must not
        // route an item to the transcode fallback for the whole TTL (L6).
        let retry_cutoff = SystemTime::now()
            .checked_sub(RETRY_FAILED_AFTER)
            .unwrap_or(UNIX_EPOCH);

        let mut entries = match tokio::fs::read_dir(&self.cache_dir).await {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(0),
            Err(e) => {
                return Err(RemuxError::Io(format!(
                    "failed to read remux cache dir {}: {e}",
                    self.cache_dir.display()
                )));
            }
        };

        let mut removed: u64 = 0;
        while let Some(entry) = entries
            .next_entry()
            .await
            .map_err(|e| RemuxError::Io(format!("failed to read remux cache entry: {e}")))?
        {
            // Only item subdirectories (`<item_id>/`) hold cache files; the
            // cache root holds nothing else.
            let Ok(ft) = entry.file_type().await else {
                continue;
            };
            if !ft.is_dir() {
                continue;
            }
            let item_dir = entry.path();

            let mut files = match tokio::fs::read_dir(&item_dir).await {
                Ok(files) => files,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => {
                    return Err(RemuxError::Io(format!(
                        "failed to read remux item dir {}: {e}",
                        item_dir.display()
                    )));
                }
            };
            while let Some(file) = files
                .next_entry()
                .await
                .map_err(|e| RemuxError::Io(format!("failed to read remux cache file: {e}")))?
            {
                let name = file.file_name();
                let name_str = name.to_string_lossy();
                let is_failed_marker = name_str.ends_with(FAILED_MARKER_SUFFIX);
                let stale = file
                    .metadata()
                    .await
                    .ok()
                    .and_then(|m| m.modified().ok())
                    .is_some_and(|m| {
                        if is_failed_marker {
                            m <= retry_cutoff
                        } else {
                            m <= cutoff
                        }
                    });
                if stale {
                    match tokio::fs::remove_file(file.path()).await {
                        Ok(()) => removed += 1,
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                        Err(e) => {
                            tracing::warn!(
                                path = %file.path().display(),
                                error = %e,
                                "failed to remove expired remux cache file"
                            );
                        }
                    }
                }
            }

            // Per-item anchor cap (M4): the cache key carries the anchor (WI-5
            // v2 contract), so a movie watched with N far-seeks accumulates N
            // finalized fMP4s, each ~1× the source. Keep the newest
            // MAX_REMUX_ANCHORS_PER_ITEM completed entries per item and drop
            // the rest — disk growth is bounded by the cap, not by seek
            // habits. Only finalized files (with a `.done` marker) count;
            // growing partials belong to live jobs and are never touched.
            let mut completed: Vec<(SystemTime, PathBuf)> = Vec::new();
            let mut item_files = match tokio::fs::read_dir(&item_dir).await {
                Ok(files) => files,
                Err(_) => continue,
            };
            while let Some(file) = item_files.next_entry().await.ok().flatten() {
                let path = file.path();
                if !path.to_string_lossy().ends_with(".mp4") {
                    continue;
                }
                if !file_exists(&Self::done_marker_for(&path)).await {
                    continue;
                }
                let modified = file.metadata().await.ok().and_then(|m| m.modified().ok());
                if let Some(m) = modified {
                    completed.push((m, path));
                }
            }
            if completed.len() > MAX_REMUX_ANCHORS_PER_ITEM {
                completed.sort_by_key(|(m, _)| *m);
                for (_, path) in completed
                    .iter()
                    .take(completed.len() - MAX_REMUX_ANCHORS_PER_ITEM)
                {
                    // Count every file actually deleted (mp4 + markers), the
                    // same accounting the stale pass uses.
                    for victim in [
                        path.clone(),
                        Self::done_marker_for(path),
                        Self::failed_marker_for(path),
                    ] {
                        if let Ok(()) = tokio::fs::remove_file(victim).await {
                            removed += 1;
                        }
                    }
                }
            }

            // An item dir with no cache files left is pure overhead — remove
            // it so the cache root only lists items with live entries.
            let Ok(mut remaining) = tokio::fs::read_dir(&item_dir).await else {
                continue;
            };
            if remaining
                .next_entry()
                .await
                .map(|e| e.is_none())
                .unwrap_or(false)
            {
                let _ = tokio::fs::remove_dir(&item_dir).await;
            }
        }

        Ok(removed)
    }
}

async fn file_exists(path: &Path) -> bool {
    tokio::fs::metadata(path).await.is_ok()
}

/// A [`GrowingRemux`] handle for a running job — the route's growing-stream
/// reader consumes the outcome flags.
fn growing_handle(target: PathBuf, entry: &InFlightRemux) -> GrowingRemux {
    GrowingRemux {
        path: target,
        exited: entry.exited.clone(),
        success: entry.success.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ItemId;
    use std::time::Duration;

    /// A runner that copies the source to the output (no ffmpeg needed) after
    /// a brief yield, so the spawned task and the test can interleave.
    #[derive(Debug, Default, Clone)]
    struct CopyRemuxRunner {
        calls: Arc<std::sync::atomic::AtomicUsize>,
    }

    impl CopyRemuxRunner {
        fn call_count(&self) -> usize {
            self.calls.load(std::sync::atomic::Ordering::SeqCst)
        }
    }

    #[async_trait]
    impl RemuxRunner for CopyRemuxRunner {
        async fn remux(
            &self,
            input: &Path,
            output: &Path,
            _start_seconds: f64,
            _cancel: CancellationToken,
        ) -> Result<(), RemuxRunError> {
            self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if let Some(parent) = output.parent() {
                tokio::fs::create_dir_all(parent)
                    .await
                    .map_err(|e| RemuxRunError::SpawnError(e.to_string()))?;
            }
            // Yield so the service's Growing handle is returned and the
            // partial can be observed mid-run by tests.
            tokio::task::yield_now().await;
            tokio::fs::copy(input, output)
                .await
                .map(|_| ())
                .map_err(|e| RemuxRunError::SpawnError(e.to_string()))
        }
    }

    /// A runner that fails every run.
    #[derive(Debug, Default, Clone)]
    struct FailingRemuxRunner;

    #[async_trait]
    impl RemuxRunner for FailingRemuxRunner {
        async fn remux(
            &self,
            _input: &Path,
            _output: &Path,
            _start_seconds: f64,
            _cancel: CancellationToken,
        ) -> Result<(), RemuxRunError> {
            Err(RemuxRunError::RemuxFailed {
                status: "exit status: 1".into(),
                stderr: "boom".into(),
            })
        }
    }

    /// A runner that blocks until released — the growing-phase stand-in.
    /// `started` is a lossless channel: each run signals once (a Notify could
    /// be missed by a late awaiter).
    #[derive(Clone)]
    struct GatedRemuxRunner {
        started: tokio::sync::mpsc::Sender<()>,
        release: Arc<Notify>,
    }

    #[async_trait]
    impl RemuxRunner for GatedRemuxRunner {
        async fn remux(
            &self,
            _input: &Path,
            output: &Path,
            _start_seconds: f64,
            cancel: CancellationToken,
        ) -> Result<(), RemuxRunError> {
            if let Some(parent) = output.parent() {
                let _ = tokio::fs::create_dir_all(parent).await;
            }
            let _ = tokio::fs::write(output, b"partial-bytes").await;
            let _ = self.started.send(()).await;
            tokio::select! {
                _ = self.release.notified() => Ok(()),
                _ = cancel.cancelled() => Err(RemuxRunError::Cancelled),
            }
        }
    }

    fn item_id() -> ItemId {
        ItemId::parse_str("0195a9f0-0000-7000-8000-000000000000").expect("valid item id")
    }

    /// Build a service + a real source file. The source tempdir is returned
    /// so it outlives the test's use of the path (dropping it would delete
    /// the file the copy runner reads).
    async fn service_with(
        runner: Arc<dyn RemuxRunner>,
        cache_dir: &Path,
    ) -> (RemuxService, PathBuf, tempfile::TempDir) {
        let source_dir = tempfile::tempdir().expect("source tempdir");
        let source = source_dir.path().join("movie.mkv");
        tokio::fs::write(&source, b"source-bytes")
            .await
            .expect("write source");
        (
            RemuxService::with_runner(runner, cache_dir.to_path_buf(), 2, 3600),
            source,
            source_dir,
        )
    }

    /// Wait until the growing job exits (success or failure).
    async fn settle(handle: &GrowingRemux) {
        let mut spins = 0;
        while !handle.exited() && spins < 10_000 {
            tokio::time::sleep(Duration::from_millis(2)).await;
            spins += 1;
        }
        assert!(handle.exited(), "job did not exit");
    }

    #[tokio::test]
    async fn cache_hit_does_not_rerun_the_runner() {
        let cache = tempfile::tempdir().expect("cache tempdir");
        let runner = Arc::new(CopyRemuxRunner::default());
        let (service, source, _source_dir) = service_with(runner.clone(), cache.path()).await;

        let first = service
            .ensure_remuxed(&item_id(), &source, 12, 1, 0.0)
            .await
            .expect("first ensure");
        let RemuxTarget::Growing { handle } = first else {
            panic!("first request must grow");
        };
        settle(&handle).await;

        let second = service
            .ensure_remuxed(&item_id(), &source, 12, 1, 0.0)
            .await
            .expect("second ensure");
        assert!(matches!(second, RemuxTarget::Complete { .. }));
        assert_eq!(runner.call_count(), 1, "the cached file must not re-run");
    }

    #[tokio::test]
    async fn source_change_invalidates_the_cache_key() {
        let cache = tempfile::tempdir().expect("cache tempdir");
        let runner = Arc::new(CopyRemuxRunner::default());
        let (service, source, _source_dir) = service_with(runner.clone(), cache.path()).await;

        let first = service
            .ensure_remuxed(&item_id(), &source, 12, 1, 0.0)
            .await
            .expect("first ensure");
        let RemuxTarget::Growing { handle } = first else {
            panic!("first request must grow");
        };
        settle(&handle).await;

        // Same size, new mtime (an in-place rewrite) → a fresh key → re-run.
        let second = service
            .ensure_remuxed(&item_id(), &source, 12, 2, 0.0)
            .await
            .expect("second ensure");
        let RemuxTarget::Growing {
            handle: second_handle,
        } = second
        else {
            panic!("a changed source must grow");
        };
        settle(&second_handle).await;
        assert_eq!(runner.call_count(), 2, "a changed source must re-remux");
    }

    #[tokio::test]
    async fn anchor_is_part_of_the_cache_key() {
        let cache = tempfile::tempdir().expect("cache tempdir");
        let runner = Arc::new(CopyRemuxRunner::default());
        let (service, source, _source_dir) = service_with(runner.clone(), cache.path()).await;

        // Same source, different anchors → distinct cache entries (WI-5 v2).
        let a = service
            .ensure_remuxed(&item_id(), &source, 12, 1, 754.0)
            .await
            .expect("anchor ensure");
        let RemuxTarget::Growing { handle: ha } = a else {
            panic!("first anchor request must grow");
        };
        settle(&ha).await;

        let b = service
            .ensure_remuxed(&item_id(), &source, 12, 1, 0.0)
            .await
            .expect("zero-anchor ensure");
        let RemuxTarget::Growing { handle: hb } = b else {
            panic!("zero-anchor request must grow");
        };
        settle(&hb).await;

        assert_eq!(runner.call_count(), 2, "each anchor is its own cache entry");
        // Both files coexist under the item dir (two fMP4s + two markers).
        let mut names = Vec::new();
        let mut entries = tokio::fs::read_dir(service.cache_dir().join(item_id().to_string()))
            .await
            .expect("item dir");
        while let Some(entry) = entries.next_entry().await.expect("entry") {
            names.push(entry.file_name().to_string_lossy().to_string());
        }
        names.sort();
        assert_eq!(
            names,
            vec![
                "1-12-0.000.mp4",
                "1-12-0.000.mp4.done",
                "1-12-754.000.mp4",
                "1-12-754.000.mp4.done",
            ]
        );
    }

    #[tokio::test]
    async fn stale_partial_without_marker_is_removed_and_rerun() {
        let cache = tempfile::tempdir().expect("cache tempdir");
        let runner = Arc::new(CopyRemuxRunner::default());
        let (service, source, _source_dir) = service_with(runner.clone(), cache.path()).await;

        // Simulate a crashed job: a partial file with no marker and no job.
        let target = service.remux_path(&item_id(), 12, 1, 0.0);
        tokio::fs::create_dir_all(target.parent().unwrap())
            .await
            .expect("cache dir");
        tokio::fs::write(&target, b"partial")
            .await
            .expect("partial write");

        let resolved = service
            .ensure_remuxed(&item_id(), &source, 12, 1, 0.0)
            .await
            .expect("ensure");
        let RemuxTarget::Growing { handle } = resolved else {
            panic!("stale partial must be re-remuxed");
        };
        settle(&handle).await;

        assert!(service.is_complete(&target).await, "rerun must complete");
        assert_eq!(runner.call_count(), 1);
    }

    #[tokio::test]
    async fn concurrent_requests_for_the_same_target_run_once() {
        let cache = tempfile::tempdir().expect("cache tempdir");
        let runner = Arc::new(CopyRemuxRunner::default());
        let (service, source, _source_dir) = service_with(runner.clone(), cache.path()).await;
        let service = std::sync::Arc::new(service);

        let mut handles = Vec::new();
        for _ in 0..4 {
            let service = service.clone();
            let source = source.clone();
            handles.push(tokio::spawn(async move {
                service
                    .ensure_remuxed(&item_id(), &source, 12, 1, 0.0)
                    .await
                    .expect("ensure")
            }));
        }
        let results = futures_util::future::join_all(handles).await;
        // Every caller gets a handle; the first two may be Growing, the rest
        // resolve to whatever state the run reached — but exactly one job runs.
        assert_eq!(results.len(), 4);
        // Settle: all four must eventually see a complete cache entry.
        let service = service.clone();
        let mut spins = 0;
        loop {
            let complete = service
                .is_complete(&service.remux_path(&item_id(), 12, 1, 0.0))
                .await;
            if complete {
                break;
            }
            assert!(spins < 10_000, "remux never completed");
            tokio::time::sleep(Duration::from_millis(2)).await;
            spins += 1;
        }
        assert_eq!(runner.call_count(), 1, "concurrent requests run once");
    }

    #[tokio::test]
    async fn failed_remux_removes_the_partial_file_and_retries() {
        let cache = tempfile::tempdir().expect("cache tempdir");
        let failing = Arc::new(FailingRemuxRunner);
        let (service, source, _source_dir) = service_with(failing.clone(), cache.path()).await;

        let first = service
            .ensure_remuxed(&item_id(), &source, 12, 1, 0.0)
            .await
            .expect("first ensure");
        let RemuxTarget::Growing { handle } = first else {
            panic!("first request must grow");
        };
        settle(&handle).await;
        assert!(!handle.succeeded());

        // Nothing left behind — the next request retries instead of serving
        // a truncated file.
        let target = service.remux_path(&item_id(), 12, 1, 0.0);
        assert!(!file_exists(&target).await, "partial must be removed");

        let second = service
            .ensure_remuxed(&item_id(), &source, 12, 1, 0.0)
            .await
            .expect("second ensure");
        assert!(matches!(second, RemuxTarget::Growing { .. }), "must retry");
    }

    #[tokio::test]
    async fn re_anchor_cancels_the_previous_job_for_the_item() {
        let cache = tempfile::tempdir().expect("cache tempdir");
        let (started_tx, mut started_rx) = tokio::sync::mpsc::channel(8);
        let runner = Arc::new(GatedRemuxRunner {
            started: started_tx,
            release: Arc::new(Notify::new()),
        });
        let (service, source, _source_dir) = service_with(runner.clone(), cache.path()).await;

        // Anchor 1 starts and blocks (growing).
        let first = service
            .ensure_remuxed(&item_id(), &source, 12, 1, 100.0)
            .await
            .expect("first ensure");
        let RemuxTarget::Growing { handle: h1 } = first else {
            panic!("first must grow");
        };
        started_rx.recv().await.expect("first job started");

        // A new anchor for the same item cancels the first job (re-anchor).
        let second = service
            .ensure_remuxed(&item_id(), &source, 12, 1, 500.0)
            .await
            .expect("second ensure");
        let RemuxTarget::Growing { handle: h2 } = second else {
            panic!("second must grow");
        };
        started_rx.recv().await.expect("second job started");

        // The first job exits CANCELLED and its partial is removed.
        settle(&h1).await;
        assert!(!h1.succeeded(), "cancelled job must not succeed");
        assert!(
            !file_exists(&service.remux_path(&item_id(), 12, 1, 100.0)).await,
            "cancelled job's partial must be removed"
        );

        // The second job is still growing — release it and it completes.
        runner.release.notify_waiters();
        settle(&h2).await;
        assert!(h2.succeeded(), "second job must complete");
        assert!(
            service
                .is_complete(&service.remux_path(&item_id(), 12, 1, 500.0))
                .await
        );
    }

    #[tokio::test]
    async fn cleanup_removes_only_stale_files_and_empty_dirs() {
        let cache = tempfile::tempdir().expect("cache tempdir");
        let runner = Arc::new(CopyRemuxRunner::default());
        let (service, source, _source_dir) = service_with(runner.clone(), cache.path()).await;

        let first = service
            .ensure_remuxed(&item_id(), &source, 12, 1, 0.0)
            .await
            .expect("ensure");
        let RemuxTarget::Growing { handle } = first else {
            panic!("first request must grow");
        };
        settle(&handle).await;
        assert!(
            service
                .is_complete(&service.remux_path(&item_id(), 12, 1, 0.0))
                .await
        );

        // Age the item dir's files beyond the TTL, then clean.
        let item_dir = service.cache_dir().join(item_id().to_string());
        let cutoff = SystemTime::now() - service.ttl() - Duration::from_secs(10);
        let mut entries = tokio::fs::read_dir(&item_dir).await.expect("item dir");
        while let Some(entry) = entries.next_entry().await.expect("entry") {
            set_mtime(&entry.path(), cutoff).await;
        }

        let removed = service.cleanup_expired().await.expect("cleanup");
        assert_eq!(removed, 2, "the fMP4 and its .done marker both expire");
        assert!(
            !file_exists(&service.cache_dir().join(item_id().to_string())).await,
            "the emptied item dir is pruned"
        );
    }

    async fn set_mtime(path: &Path, time: SystemTime) {
        let file = std::fs::File::open(path).expect("open for mtime");
        file.set_times(std::fs::FileTimes::new().set_modified(time))
            .expect("set mtime");
    }

    #[tokio::test]
    async fn cleanup_caps_finalized_anchors_per_item() {
        // M4: the anchor-keyed cache must not grow unboundedly with seek
        // habits — only the newest MAX_REMUX_ANCHORS_PER_ITEM completed
        // entries per item survive a cleanup pass; growing partials (no
        // `.done` marker, owned by a live job) are never touched.
        let cache = tempfile::tempdir().expect("cache tempdir");
        let service = RemuxService::new(cache.path().to_path_buf(), 2, 3600);
        let id = item_id();
        let dir = cache.path().join(id.to_string());
        tokio::fs::create_dir_all(&dir).await.expect("item dir");

        // Five completed anchors at staggered mtimes (i is both the mtime and
        // the size so the filenames are unique). All within the TTL — only
        // the per-item cap pass should reap the oldest two.
        for i in 0..5u64 {
            let target = service.remux_path(&id, i, i as i64, 0.0);
            tokio::fs::write(&target, b"data").await.expect("write");
            tokio::fs::write(RemuxService::done_marker_for(&target), b"")
                .await
                .expect("marker");
            // Stagger: i=0 oldest (600 s ago), i=4 newest (200 s ago) — all
            // well inside the 1 h TTL.
            let mtime = SystemTime::now() - Duration::from_secs(600 - i * 100);
            set_mtime(&target, mtime).await;
            set_mtime(&RemuxService::done_marker_for(&target), mtime).await;
        }
        // A growing partial (file, no marker, no job) must survive the cap.
        let partial = dir.join("99-99-99.000.mp4");
        tokio::fs::write(&partial, b"partial").await.expect("write");

        let removed = service.cleanup_expired().await.expect("cleanup");
        // Two oldest anchors + their two `.done` markers; the partial stays.
        assert_eq!(removed, 4, "oldest anchors (mp4 + marker each) expire");
        let mut remaining: Vec<String> = Vec::new();
        let mut dir_entries = tokio::fs::read_dir(&dir).await.expect("read dir");
        while let Some(entry) = dir_entries.next_entry().await.expect("entry") {
            remaining.push(entry.file_name().to_string_lossy().into_owned());
        }
        assert_eq!(
            remaining.len(),
            7,
            "3 newest anchors + 3 markers + the partial"
        );
        // The newest three anchors survive (mtime-staggered 2,3,4); 0 and 1
        // were reaped along with their markers.
        for i in ["2-", "3-", "4-"] {
            assert!(
                remaining.iter().any(|n| n.starts_with(i)),
                "anchor {i} survives the cap"
            );
        }
        assert!(
            remaining.iter().any(|n| n == "99-99-99.000.mp4"),
            "a growing partial is never reaped by the cap pass"
        );
    }

    #[tokio::test]
    async fn cleanup_expires_failed_tombstones_on_the_retry_cadence() {
        // L6: a transient remux failure (disk full, codec hiccup) must not
        // route the item to the transcode fallback for the whole TTL — the
        // `.failed` tombstone expires after RETRY_FAILED_AFTER so the remux
        // retries.
        let cache = tempfile::tempdir().expect("cache tempdir");
        let service = RemuxService::new(cache.path().to_path_buf(), 2, 3600);
        let dir = cache.path().join(item_id().to_string());
        tokio::fs::create_dir_all(&dir).await.expect("item dir");

        let old_marker = RemuxService::failed_marker_for(&dir.join("1-1-0.000.mp4"));
        tokio::fs::write(&old_marker, b"").await.expect("write");
        set_mtime(
            &old_marker,
            SystemTime::now() - RETRY_FAILED_AFTER - Duration::from_secs(60),
        )
        .await;
        let fresh_marker = RemuxService::failed_marker_for(&dir.join("2-2-0.000.mp4"));
        tokio::fs::write(&fresh_marker, b"").await.expect("write");

        let removed = service.cleanup_expired().await.expect("cleanup");
        assert_eq!(removed, 1, "only the aged tombstone expires");
        assert!(!file_exists(&old_marker).await, "aged tombstone is gone");
        assert!(file_exists(&fresh_marker).await, "fresh tombstone stays");
    }

    /// R1: once shutdown starts, a new remux is refused before a run task (or
    /// ffmpeg) is created.
    #[tokio::test]
    async fn remux_refuses_new_work_once_shutdown_began() {
        let cache = tempfile::tempdir().expect("cache tempdir");
        let runner = Arc::new(CopyRemuxRunner::default());
        let coordinator = crate::shutdown::ShutdownCoordinator::new();
        coordinator.shutdown(Duration::from_millis(10)).await;
        let (service, source, _source_dir) = service_with(runner.clone(), cache.path()).await;
        let service = service.with_shutdown(coordinator);

        let result = service
            .ensure_remuxed(&item_id(), &source, 12, 1, 0.0)
            .await;
        assert!(
            matches!(result, Err(RemuxError::ShuttingDown)),
            "shutdown must refuse the remux"
        );
        assert_eq!(runner.call_count(), 0, "no run may be spawned");
    }
}
