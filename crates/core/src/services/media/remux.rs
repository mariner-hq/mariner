//! mkv→fMP4 remux (Direct Stream): when the browser can play the source's
//! **codecs** but not its **container**, copy it into fragmented MP4 with
//! `-c copy` and cache the result.
//!
//! The cache key includes item, source mtime and size, anchor and selected
//! audio index. Omitting the index preserves existing cache paths.
//!
//! A semaphore bounds parallel ffmpeg processes and an in-flight map dedupes
//! requests for the same target, so two tabs don't remux twice. A job spawns
//! as a background task and returns a [`GrowingRemux`] handle at once: the
//! route streams the partial and flips to Range serving when `.done` appears.
//! A new anchor or track can reclaim an abandoned job for the same item.
//! Active readers keep their producer, including readers on other tracks.

use crate::ItemId;
#[cfg(test)]
use async_trait::async_trait;
pub use mariner_media::remux::{FfmpegRemuxRunner, RemuxRunError, RemuxRunner};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use thiserror::Error;
use tokio::io::AsyncReadExt;
use tokio::sync::{Mutex, Notify, Semaphore};
use tokio_util::sync::CancellationToken;

// ---------------------------------------------------------------------------
// Error types
// ---------------------------------------------------------------------------

#[derive(Error, Debug)]
#[non_exhaustive]
pub enum RemuxError {
    #[error("remux io error: {0}")]
    Io(String),

    #[error(transparent)]
    Runner(#[from] RemuxRunError),

    /// The process is shutting down and must not start another remux.
    #[error("the server is shutting down")]
    ShuttingDown,

    /// No remux slot became free before the acquire deadline.
    #[error("all remux slots are busy; try again shortly")]
    Busy,
}

// ---------------------------------------------------------------------------
// RemuxService
// ---------------------------------------------------------------------------

/// Mirrors the `remux.ttl_seconds` config default.
const DEFAULT_REMUX_TTL_SECONDS: u64 = 604_800;

const DEFAULT_ACQUIRE_TIMEOUT: Duration = Duration::from_secs(15);

/// `<cache file>.mp4.done` — its existence flips the serving mode from growing
/// (chunked stream) to finalized (Range-able); the player polls HEAD for it.
const DONE_MARKER_SUFFIX: &str = ".done";

/// `<cache file>.mp4.failed` — written when a job fails (not on a re-anchor
/// cancellation), so later requests fall back to transcode instead of spawning
/// a doomed job every time.
const FAILED_MARKER_SUFFIX: &str = ".failed";

/// Owns the on-disk cache, the concurrency bounds (semaphore + per-target
/// in-flight dedup), the re-anchor cancellation handles, and the TTL cleanup.
#[derive(Clone)]
pub struct RemuxService {
    cache_dir: PathBuf,
    runner: Arc<dyn RemuxRunner>,
    semaphore: Arc<Semaphore>,
    ttl: Duration,
    /// Config `streaming.acquire_timeout_seconds`.
    acquire_timeout: Duration,
    /// Targets currently being remuxed; a concurrent request for one of them
    /// shares this entry (and its cancel token) instead of starting a second
    /// ffmpeg.
    in_flight: Arc<Mutex<HashMap<PathBuf, Arc<InFlightRemux>>>>,
    /// Only contenders for the same target serialize cache inspection and launch.
    starts: Arc<Mutex<HashMap<PathBuf, std::sync::Weak<Mutex<()>>>>>,
    /// Each job's token is a child of the root token, so shutdown cancels every
    /// in-flight remux and the coordinator awaits their run tasks.
    shutdown: Option<crate::shutdown::ShutdownCoordinator>,
}

/// One in-flight run: `notify` wakes the dedup waiters on every exit path, the
/// flags let the growing stream observe the outcome, and `cancel` lets a
/// re-anchor kill the job.
struct InFlightRemux {
    readers: Arc<()>,
    notify: Arc<Notify>,
    exited: Arc<AtomicBool>,
    success: Arc<AtomicBool>,
    cancel: CancellationToken,
    /// Diagnostics stamp only; nothing in the lifecycle reads it.
    started_at: Instant,
}

impl InFlightRemux {
    fn new(cancel: CancellationToken) -> Self {
        Self {
            readers: Arc::new(()),
            notify: Arc::new(Notify::new()),
            exited: Arc::new(AtomicBool::new(false)),
            success: Arc::new(AtomicBool::new(false)),
            cancel,
            started_at: Instant::now(),
        }
    }

    /// Fires on a direct cancellation (re-anchor) or on root shutdown.
    fn job_cancel_token(
        shutdown: Option<&crate::shutdown::ShutdownCoordinator>,
    ) -> CancellationToken {
        match shutdown {
            Some(coordinator) => coordinator.token().child_token(),
            None => CancellationToken::new(),
        }
    }
}

/// Identity components decoded back out of a cache path.
#[derive(Debug, Clone, PartialEq)]
struct RemuxKey {
    item_id: ItemId,
    mtime_secs: i64,
    size: u64,
    start_seconds: f64,
}

/// One in-flight job as the admin diagnostics view sees it — the cache key's
/// identity rather than the on-disk path.
#[derive(Debug, Clone, PartialEq)]
pub struct RemuxJobSnapshot {
    pub item_id: ItemId,
    pub source_size: u64,
    /// Seconds since the Unix epoch; the cache key is second-resolution.
    pub source_mtime_unix_secs: i64,
    /// The anchor the job fast-seeks to (seconds).
    pub start_seconds: f64,
    /// An exited job is normally removed from the map in the same step; this
    /// covers the settling window.
    pub exited: bool,
    pub succeeded: bool,
    pub started_at: Instant,
}

/// What a request for a remux target resolved to.
#[derive(Debug)]
pub enum RemuxTarget {
    /// The fMP4 is complete on disk — serve it through Range with a real
    /// Content-Length.
    Complete { path: PathBuf },
    /// A job is running: the route streams the growing file until it exits.
    Growing { handle: GrowingRemux },
}

/// A running remux job, as seen by the route's growing-file stream.
#[derive(Debug, Clone)]
pub struct GrowingRemux {
    // The producer holds one reference. Each response holds another through EOF.
    _reader: Arc<()>,
    /// The partial path; it may not exist for the first ~100 ms after spawn.
    pub path: PathBuf,
    exited: Arc<AtomicBool>,
    success: Arc<AtomicBool>,
}

impl GrowingRemux {
    /// After this no more bytes land in `path` (on failure the partial is
    /// removed).
    pub fn exited(&self) -> bool {
        self.exited.load(Ordering::Acquire)
    }

    pub fn succeeded(&self) -> bool {
        self.success.load(Ordering::Acquire)
    }

    /// Stream the growing file as the job writes it.
    ///
    /// At the current EOF it waits for more bytes instead of ending, and ends
    /// with an `io::Error` item on failure so the player surfaces its retry
    /// overlay rather than stalling. HTTP-agnostic; the API wraps it in a body.
    pub fn into_stream(
        self,
    ) -> impl futures_util::Stream<Item = Result<Vec<u8>, std::io::Error>> + Send + 'static {
        let (tx, rx) = tokio::sync::mpsc::channel::<Result<Vec<u8>, std::io::Error>>(8);
        let path = self.path.clone();
        tokio::spawn(async move {
            // The job writes the header within ~100 ms; on failure it removes the
            // partial and exits, which bounds this wait.
            let mut file = loop {
                // Only an open issued after publication can establish that
                // the finished job left no output. The file may appear while
                // the first open's NotFound result waits on the executor.
                let final_open = self.exited();
                match tokio::fs::File::open(&path).await {
                    Ok(f) => break f,
                    Err(error) if final_open => {
                        let _ = tx.send(Err(error)).await;
                        return;
                    }
                    Err(_) if self.exited() => continue,
                    Err(_) => tokio::select! {
                        _ = tx.closed() => return,
                        _ = tokio::time::sleep(REMUX_GROW_POLL) => {}
                    },
                }
            };

            let mut buf = vec![0u8; REMUX_GROW_CHUNK];
            loop {
                // EOF from a read started before publication can predate
                // the final write. Drain once more after observing exit.
                let final_read = self.exited();
                let n = match file.read(&mut buf).await {
                    Ok(n) => n,
                    Err(error) => {
                        let _ = tx.send(Err(error)).await;
                        return;
                    }
                };
                if n == 0 {
                    // Current EOF: regular-file reads re-check the size, so a
                    // growing file yields more next time; only the job's exit ends
                    // the stream.
                    if final_read {
                        if !self.succeeded() {
                            let _ = tx.send(Err(std::io::Error::other("remux failed"))).await;
                        }
                        return;
                    }
                    if self.exited() {
                        continue;
                    }
                    // A disconnect is only observable on send, so select on
                    // `tx.closed` too — a dropped receiver must free this task and
                    // its fd now, not at job exit.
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

/// The remux outpaces playback 50–200×, so a 250 ms poll is far finer than the
/// bitrate needs.
const REMUX_GROW_POLL: Duration = Duration::from_millis(250);
const REMUX_GROW_CHUNK: usize = 64 * 1024;
/// Bounds the anchor-keyed cache's worst-case disk footprint per item.
const MAX_REMUX_ANCHORS_PER_ITEM: usize = 3;
/// A transient failure must not route an item to transcode for the whole TTL.
const RETRY_FAILED_AFTER: Duration = Duration::from_secs(3600);

/// Receiver half: the spawned task owns the file I/O so nothing blocks here.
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
    /// `max_concurrent` bounds parallel subprocesses, `ttl_seconds` bounds
    /// cached-file age (0 falls back to the config default). Uses the default
    /// shared streaming acquire/stall limits.
    pub fn new(cache_dir: PathBuf, max_concurrent: usize, ttl_seconds: u64) -> Self {
        Self::with_runner(
            Arc::new(FfmpegRemuxRunner::new()),
            cache_dir,
            max_concurrent,
            ttl_seconds,
        )
    }

    /// Build the production ffmpeg runner with the configured shared streaming
    /// lifecycle limits.
    pub fn with_streaming_limits(
        cache_dir: PathBuf,
        max_concurrent: usize,
        ttl_seconds: u64,
        acquire_timeout: Duration,
        stall_timeout: Duration,
    ) -> Self {
        let runner = FfmpegRemuxRunner::new().with_stall_timeout(stall_timeout);
        Self::with_runner(Arc::new(runner), cache_dir, max_concurrent, ttl_seconds)
            .with_acquire_timeout(acquire_timeout)
    }

    /// With an injected runner (tests use a stub).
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
            acquire_timeout: DEFAULT_ACQUIRE_TIMEOUT,
            in_flight: Arc::new(Mutex::new(HashMap::new())),
            starts: Arc::default(),
            shutdown: None,
        }
    }

    /// Override the shared slot-acquire deadline (used by config wiring/tests).
    pub fn with_acquire_timeout(mut self, timeout: Duration) -> Self {
        self.acquire_timeout = timeout;
        self
    }

    /// In-flight remuxes are cancelled and their run tasks awaited at shutdown.
    pub fn with_shutdown(mut self, coordinator: crate::shutdown::ShutdownCoordinator) -> Self {
        self.shutdown = Some(coordinator);
        self
    }

    pub fn cache_dir(&self) -> &Path {
        &self.cache_dir
    }

    pub fn ttl(&self) -> Duration {
        self.ttl
    }

    /// The same cadence [`Self::cleanup_expired`] applies, exposed so startup
    /// reconciliation cannot drift from it.
    pub fn retry_after(&self) -> Duration {
        RETRY_FAILED_AFTER
    }

    /// Pure path math, no I/O. mtime+size means a changed source gets a fresh
    /// path; the anchor means a resume at 42 s and a play from 0 are distinct
    /// entries.
    pub fn remux_path(
        &self,
        item_id: &ItemId,
        size: u64,
        mtime_secs: i64,
        start_seconds: f64,
    ) -> PathBuf {
        self.audio_path(item_id, size, mtime_secs, start_seconds, None)
    }

    pub(crate) fn audio_path(
        &self,
        item_id: &ItemId,
        size: u64,
        mtime_secs: i64,
        start_seconds: f64,
        audio_index: Option<i64>,
    ) -> PathBuf {
        let suffix = audio_index.map(|i| format!("-a{i}")).unwrap_or_default();
        self.cache_dir.join(item_id.to_string()).join(format!(
            "{mtime_secs}-{size}-{start_seconds:.3}{suffix}.mp4"
        ))
    }

    /// Inverse of [`Self::remux_path`] for the diagnostics view, which needs
    /// identity rather than the path. `None` for anything this service did not
    /// mint — never fabricate an id.
    fn remux_key_from_path(cache_dir: &Path, target: &Path) -> Option<RemuxKey> {
        let relative = target.strip_prefix(cache_dir).ok()?;
        let mut components = relative.components();
        let item = components.next()?.as_os_str().to_str()?;
        let file = components.next()?.as_os_str().to_str()?;
        if components.next().is_some() {
            return None;
        }
        let stem = file.strip_suffix(".mp4")?;
        let stem = match stem.rsplit_once("-a") {
            Some((base, index)) => {
                index.parse::<u64>().ok()?;
                base
            }
            None => stem,
        };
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

    /// Its existence flips the serving mode from growing to finalized.
    pub fn done_marker_for(target: &Path) -> PathBuf {
        let mut marker = target.as_os_str().to_owned();
        marker.push(DONE_MARKER_SUFFIX);
        PathBuf::from(marker)
    }

    /// Written when a job fails, so the decision layer falls back to transcode
    /// instead of re-spawning a doomed job on every request.
    pub fn failed_marker_for(target: &Path) -> PathBuf {
        let mut marker = target.as_os_str().to_owned();
        marker.push(FAILED_MARKER_SUFFIX);
        PathBuf::from(marker)
    }

    /// Complete = the fMP4 AND its `.done` marker; a file without a marker is
    /// a growing job or a stale partial, never served as finalized.
    pub async fn is_complete(&self, target: &Path) -> bool {
        if !file_exists(target).await {
            return false;
        }
        file_exists(&Self::done_marker_for(target)).await
    }

    /// A `.failed` tombstone exists, so the decision layer routes to transcode.
    /// Cleanup sweeps it on a shorter cadence than the TTL so transient
    /// failures retry.
    pub async fn is_failed(&self, target: &Path) -> bool {
        file_exists(&Self::failed_marker_for(target)).await
    }

    /// A handle for an already-running job on `target`, or `None`. The guest
    /// path uses this to SHARE a job, never to spawn one.
    pub async fn in_flight_handle(&self, target: &Path) -> Option<GrowingRemux> {
        let map = self.in_flight.lock().await;
        let entry = map.get(target)?;
        (!entry.cancel.is_cancelled()).then(|| growing_handle(target.to_path_buf(), entry))
    }

    /// Snapshots of every in-flight job for the diagnostics view: one lock pass
    /// copies the handles, then each path is decoded to its identity. Malformed
    /// keys are skipped rather than reported with a fabricated id.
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

    /// Test-only seam so diagnostics tests need no ffmpeg.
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

    /// Ensure a remux exists for `source` anchored at `start_seconds`:
    /// [`RemuxTarget::Complete`] when it is already cached (every play after
    /// the first), [`RemuxTarget::Growing`] otherwise.
    ///
    /// Never blocks — a first play spawns the job as a background task so the
    /// route can stream the partial within ~1–2 s. Concurrent requests share
    /// the job; a stale partial (file, no marker, no job) is deleted and re-run.
    pub async fn ensure_remuxed(
        &self,
        item_id: &ItemId,
        source: &Path,
        size: u64,
        mtime_secs: i64,
        start_seconds: f64,
    ) -> Result<RemuxTarget, RemuxError> {
        self.ensure_audio_remux(item_id, source, size, mtime_secs, start_seconds, None)
            .await
    }

    pub(crate) async fn ensure_audio_remux(
        &self,
        item_id: &ItemId,
        source: &Path,
        size: u64,
        mtime_secs: i64,
        start_seconds: f64,
        audio_index: Option<i64>,
    ) -> Result<RemuxTarget, RemuxError> {
        // Refuse new work once shutdown began: the coordinator would reject the
        // run task after its entry was claimed.
        if self
            .shutdown
            .as_ref()
            .is_some_and(crate::shutdown::ShutdownCoordinator::is_shutting_down)
        {
            return Err(RemuxError::ShuttingDown);
        }
        let target = self.audio_path(item_id, size, mtime_secs, start_seconds, audio_index);

        if self.is_complete(&target).await {
            return Ok(RemuxTarget::Complete { path: target });
        }

        // A cancelled request releases this lock without exposing an orphaned
        // job. The weak index retains no owners once the last contender exits.
        let start = {
            let mut starts = self.starts.lock().await;
            starts.retain(|_, lock| lock.strong_count() > 0);
            starts
                .get(&target)
                .and_then(std::sync::Weak::upgrade)
                .unwrap_or_else(|| {
                    let lock = Arc::new(Mutex::new(()));
                    starts.insert(target.clone(), Arc::downgrade(&lock));
                    lock
                })
        };
        let deadline = tokio::time::Instant::now() + self.acquire_timeout;
        let _start = tokio::time::timeout_at(deadline, start.lock())
            .await
            .map_err(|_| RemuxError::Busy)?;

        // Register readers under the same lock as reclamation. A rapid
        // switch back must wait for the cancelled writer to unlink its file.
        let settling = {
            let map = self.in_flight.lock().await;
            match map.get(&target) {
                Some(entry) if entry.cancel.is_cancelled() => {
                    Some(Arc::clone(&entry.notify).notified_owned())
                }
                Some(entry) => {
                    return Ok(RemuxTarget::Growing {
                        handle: growing_handle(target, entry),
                    });
                }
                None => None,
            }
        };
        if let Some(done) = settling {
            tokio::time::timeout_at(deadline, done)
                .await
                .map_err(|_| RemuxError::Busy)?;
        }

        // The previous owner can finish while we wait for the startup lock.
        if self.is_complete(&target).await {
            return Ok(RemuxTarget::Complete { path: target });
        }
        // A file with no marker and no job is a stale partial — never serve it.
        if file_exists(&target).await {
            tracing::info!(
                path = %target.display(),
                "removing stale partial (no in-flight job, no completion marker)"
            );
            let _ = tokio::fs::remove_file(&target).await;
            let _ = tokio::fs::remove_file(Self::done_marker_for(&target)).await;
            let _ = tokio::fs::remove_file(Self::failed_marker_for(&target)).await;
        }

        // Reclaim before acquiring so a single-slot server can switch tracks.
        let prefix = self.cache_dir.join(item_id.to_string());
        for (path, entry) in self.in_flight.lock().await.iter() {
            if path.starts_with(&prefix) && Arc::strong_count(&entry.readers) == 1 {
                entry.cancel.cancel();
            }
        }
        let permit = tokio::time::timeout_at(deadline, self.semaphore.clone().acquire_owned())
            .await
            .map_err(|_| RemuxError::Busy)?
            .map_err(|_| RemuxError::Io("remux semaphore closed".into()))?;

        // No suspension between launching and publishing. Settlement takes
        // this same lock, so even a fast producer cannot race publication.
        let mut map = self.in_flight.lock().await;
        let entry = Arc::new(InFlightRemux::new(InFlightRemux::job_cancel_token(
            self.shutdown.as_ref(),
        )));
        let handle = growing_handle(target.clone(), &entry);
        let owner = Arc::clone(&entry);
        let key = target.clone();
        let service = self.clone();
        let source = source.to_path_buf();
        let task = async move {
            service
                .run_remux(source, target, start_seconds, audio_index, owner, permit)
                .await;
        };
        match &self.shutdown {
            Some(coordinator) => {
                if !coordinator.try_spawn("remux", task) {
                    return Err(RemuxError::ShuttingDown);
                }
            }
            None => {
                tokio::spawn(task);
            }
        }

        map.insert(key, entry);
        Ok(RemuxTarget::Growing { handle })
    }

    /// Run the subprocess, then settle the target: `.done` on success, remove
    /// the partial on failure, flag the outcome, wake the dedup waiters.
    async fn run_remux(
        &self,
        source: PathBuf,
        target: PathBuf,
        start_seconds: f64,
        audio_index: Option<i64>,
        entry: Arc<InFlightRemux>,
        permit: tokio::sync::OwnedSemaphorePermit,
    ) {
        if let Some(parent) = target.parent()
            && let Err(e) = tokio::fs::create_dir_all(parent).await
        {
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
        let result = self
            .runner
            .remux_audio(
                &source,
                &target,
                start_seconds,
                audio_index,
                entry.cancel.clone(),
            )
            .await;
        self.settle_remux_run(&target, &entry, result.map_err(RemuxError::from))
            .await;
        drop(permit);
    }

    /// Settle on every exit path: write/remove the marker and drop the entry, so
    /// a leaked entry can never strand a future request on a notify that never
    /// fires.
    async fn settle_remux_run(
        &self,
        target: &Path,
        entry: &InFlightRemux,
        result: Result<(), RemuxError>,
    ) {
        match &result {
            Ok(()) => {
                // The marker must appear only after ffmpeg closed the output —
                // the growing stream uses it to stop cleanly, not truncate.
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
                // A leftover partial would look like a cache hit on the next
                // request. A real failure (not a re-anchor cancellation) also
                // leaves a tombstone so the next request uses transcode.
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
        // Identity-guarded: a re-anchor may have removed this entry, or a new run
        // replaced it — an old run must never delete a successor's entry.
        if map
            .get(target)
            .is_some_and(|existing| Arc::ptr_eq(&existing.notify, &entry.notify))
        {
            map.remove(target);
        }
        entry.notify.notify_waiters();
    }

    /// Drop the in-flight map at startup: a restarted process cannot have a live
    /// remux, so any partial without a `.done` marker is a crash leftover.
    /// Boot-only — clearing while jobs run would orphan their handles.
    pub async fn reset_ephemeral_registry(&self) -> usize {
        let mut in_flight = self.in_flight.lock().await;
        let dropped = in_flight.len();
        in_flight.clear();
        dropped
    }

    /// Remove cache files older than the TTL and prune the item dirs they
    /// emptied; markers sit in the same dirs, so the same pass sweeps them.
    /// Files under the TTL are never touched, keeping a repeat play instant.
    pub async fn cleanup_expired(&self) -> Result<u64, RemuxError> {
        let cutoff = SystemTime::now()
            .checked_sub(self.ttl)
            .unwrap_or(UNIX_EPOCH);
        // Failed tombstones retry on a much shorter cadence than the TTL: a
        // transient failure must not route an item to transcode for the whole
        // TTL.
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
            // Only item subdirectories hold cache files.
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

            // Because the cache key carries the anchor, N far-seeks leave N
            // finalized fMP4s of ~1× the source each. Keep the newest
            // MAX_REMUX_ANCHORS_PER_ITEM; growing partials belong to live jobs
            // and are never touched.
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
                    // Count every deleted file (mp4 + markers), like the stale
                    // pass does.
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

            // Remove an emptied item dir so the cache root only lists live items.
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

/// A [`GrowingRemux`] handle for a running job.
fn growing_handle(target: PathBuf, entry: &InFlightRemux) -> GrowingRemux {
    GrowingRemux {
        _reader: Arc::clone(&entry.readers),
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

    #[test]
    fn completed_remux_is_read_even_when_first_open_missed_the_file() {
        use futures_util::StreamExt;
        // One blocking worker orders the first open before the producer. Keep
        // the async executor parked until the producer has published completion.
        let runtime = tokio::runtime::Builder::new_current_thread()
            .max_blocking_threads(1)
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("growing.mp4");
            let job = InFlightRemux::new(CancellationToken::new());
            let mut stream = growing_handle(path.clone(), &job).into_stream();
            tokio::task::yield_now().await;
            let (done, ready) = std::sync::mpsc::channel();
            tokio::task::spawn_blocking(move || {
                std::fs::write(path, [9; 1024]).unwrap();
                job.success.store(true, Ordering::Release);
                job.exited.store(true, Ordering::Release);
                done.send(()).unwrap();
            });
            ready.recv_timeout(Duration::from_secs(5)).unwrap();
            assert_eq!(
                stream.next().await.transpose().unwrap(),
                Some(vec![9; 1024])
            );
            assert!(stream.next().await.is_none());
        });
    }

    /// Copies the source to the output (no ffmpeg) after a brief yield, so the
    /// spawned task and the test can interleave.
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
            // Yield so the Growing handle is returned and the partial is
            // observable mid-run.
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

    /// Blocks until released — the growing-phase stand-in. `started` is a
    /// channel because each run must signal exactly once (a late awaiter can
    /// miss a Notify).
    #[derive(Clone)]
    struct GatedRemuxRunner {
        started: tokio::sync::mpsc::Sender<()>,
        release: Arc<Notify>,
    }

    #[async_trait]
    impl RemuxRunner for GatedRemuxRunner {
        async fn remux_audio(
            &self,
            input: &Path,
            output: &Path,
            start: f64,
            _: Option<i64>,
            cancel: CancellationToken,
        ) -> Result<(), RemuxRunError> {
            self.remux(input, output, start, cancel).await
        }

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

    /// Build a service + a real source file. The source tempdir is returned so
    /// it outlives the test (dropping it would delete the file the runner reads).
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
    async fn dropping_a_start_before_launch_leaves_the_target_retryable() {
        let cache = tempfile::tempdir().unwrap();
        let runner = Arc::new(CopyRemuxRunner::default());
        let (service, source, _dir) = service_with(runner.clone(), cache.path()).await;
        let id = item_id();
        let target = service.remux_path(&id, 12, 1, 0.0);
        let slots = service
            .semaphore
            .clone()
            .acquire_many_owned(2)
            .await
            .unwrap();
        let start = service.ensure_remuxed(&id, &source, 12, 1, 0.0);
        tokio::select! {
            result = start => panic!("unexpected startup result: {}", result.is_ok()),
            result = tokio::time::timeout(Duration::from_secs(2), async {
                loop {
                    if service.starts.lock().await.contains_key(&target) { break; }
                    tokio::task::yield_now().await;
                }
            }) => result.unwrap(),
        }
        assert!(service.in_flight_handle(&target).await.is_none());
        drop(slots);
        let RemuxTarget::Growing { handle } = service
            .ensure_remuxed(&id, &source, 12, 1, 0.0)
            .await
            .unwrap()
        else {
            panic!("retry must launch a producer");
        };
        settle(&handle).await;
        assert!(handle.succeeded());
        assert_eq!(runner.call_count(), 1);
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

        // Same size, new mtime (in-place rewrite) → a fresh key → re-run.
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

    #[test]
    fn audio_tracks_have_distinct_cache_and_failure_markers() {
        let service = RemuxService::new("cache".into(), 1, 3600);
        let id = ItemId::new();
        let a = service.audio_path(&id, 100, 1, 42.0, Some(1));
        let b = service.audio_path(&id, 100, 1, 42.0, Some(4));
        assert_ne!(a, service.remux_path(&id, 100, 1, 42.0));
        assert_ne!(
            RemuxService::done_marker_for(&a),
            RemuxService::done_marker_for(&b)
        );
        assert_eq!(
            RemuxService::remux_key_from_path(service.cache_dir(), &b)
                .unwrap()
                .start_seconds,
            42.0
        );
    }

    #[tokio::test]
    async fn anchor_is_part_of_the_cache_key() {
        let cache = tempfile::tempdir().expect("cache tempdir");
        let runner = Arc::new(CopyRemuxRunner::default());
        let (service, source, _source_dir) = service_with(runner.clone(), cache.path()).await;

        // Same source, different anchors → distinct cache entries.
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
        // Every caller gets a handle in whatever state the run reached, but
        // exactly one job runs.
        assert_eq!(results.len(), 4);
        // All four must eventually see a complete cache entry.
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

        // Nothing left behind, so the next request retries.
        let target = service.remux_path(&item_id(), 12, 1, 0.0);
        assert!(!file_exists(&target).await, "partial must be removed");

        let second = service
            .ensure_remuxed(&item_id(), &source, 12, 1, 0.0)
            .await
            .expect("second ensure");
        assert!(matches!(second, RemuxTarget::Growing { .. }), "must retry");
    }

    #[tokio::test]
    async fn re_anchor_reclaims_only_abandoned_jobs_and_preserves_other_tracks() {
        let cache = tempfile::tempdir().expect("cache tempdir");
        let (started_tx, mut started_rx) = tokio::sync::mpsc::channel(8);
        let runner = Arc::new(GatedRemuxRunner {
            started: started_tx,
            release: Arc::new(Notify::new()),
        });
        let (service, source, _source_dir) = service_with(runner.clone(), cache.path()).await;

        // Anchor 1 starts and blocks (growing).
        let first = service
            .ensure_audio_remux(&item_id(), &source, 12, 1, 100.0, Some(1))
            .await
            .expect("first ensure");
        let RemuxTarget::Growing { handle: h1 } = first else {
            panic!("first must grow");
        };
        started_rx.recv().await.expect("first job started");

        let RemuxTarget::Growing { handle: other } = service
            .ensure_audio_remux(&item_id(), &source, 12, 1, 100.0, Some(7))
            .await
            .unwrap()
        else {
            panic!("second reader must grow")
        };
        started_rx.recv().await.unwrap();
        let first_job = service.in_flight.lock().await[&h1.path].clone();
        assert!(!first_job.cancel.is_cancelled());
        drop(h1);

        // A seek can now reclaim the first track's slot, leaving track 7 alive.
        let second = service
            .ensure_audio_remux(&item_id(), &source, 12, 1, 500.0, Some(1))
            .await
            .expect("second ensure");
        let RemuxTarget::Growing { handle: h2 } = second else {
            panic!("second must grow");
        };
        started_rx.recv().await.expect("second job started");

        // The first job exits CANCELLED and its partial is removed.
        assert!(first_job.cancel.is_cancelled());
        assert!(first_job.exited.load(Ordering::Acquire));
        assert!(
            !file_exists(&service.audio_path(&item_id(), 12, 1, 100.0, Some(1))).await,
            "cancelled job's partial must be removed"
        );

        // The second job is still growing — release it and it completes.
        runner.release.notify_waiters();
        settle(&other).await;
        assert!(other.succeeded());
        settle(&h2).await;
        assert!(h2.succeeded(), "second job must complete");
        assert!(
            service
                .is_complete(&service.audio_path(&item_id(), 12, 1, 500.0, Some(1)))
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
        // Only the newest MAX_REMUX_ANCHORS_PER_ITEM completed entries survive;
        // growing partials (no `.done` marker, owned by a live job) are untouched.
        let cache = tempfile::tempdir().expect("cache tempdir");
        let service = RemuxService::new(cache.path().to_path_buf(), 2, 3600);
        let id = item_id();
        let dir = cache.path().join(id.to_string());
        tokio::fs::create_dir_all(&dir).await.expect("item dir");

        // Five completed anchors at staggered mtimes (i serves as mtime and size
        // so the filenames are unique). All within the TTL, so only the cap pass
        // reaps the oldest two.
        for i in 0..5u64 {
            let target = service.remux_path(&id, i, i as i64, 0.0);
            tokio::fs::write(&target, b"data").await.expect("write");
            tokio::fs::write(RemuxService::done_marker_for(&target), b"")
                .await
                .expect("marker");
            // i=0 is oldest (600 s), i=4 newest (200 s) — all inside the 1 h TTL.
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
        // The newest three (2, 3, 4) survive; 0 and 1 went with their markers.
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
        // A transient failure (disk full, codec hiccup) must not route the item
        // to transcode for the whole TTL: the tombstone expires after
        // RETRY_FAILED_AFTER so the remux retries.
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

    /// Once shutdown starts, a new remux is refused before a run task (or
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
    #[cfg(unix)]
    fn write_fake_executable(dir: &Path, name: &str, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join(name);
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).expect("write script");
        let mut perms = std::fs::metadata(&path)
            .expect("script metadata")
            .permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&path, perms).expect("chmod script");
        path
    }

    #[tokio::test]
    async fn semaphore_exhaustion_is_bounded_and_returns_busy() {
        let cache = tempfile::tempdir().expect("cache tempdir");
        let source_dir = tempfile::tempdir().expect("source tempdir");
        let source = source_dir.path().join("movie.mkv");
        tokio::fs::write(&source, b"source-bytes")
            .await
            .expect("write source");
        let (started_tx, mut started_rx) = tokio::sync::mpsc::channel(8);
        let release = Arc::new(Notify::new());
        let runner = Arc::new(GatedRemuxRunner {
            started: started_tx,
            release: release.clone(),
        });
        let service = RemuxService::with_runner(runner, cache.path().to_path_buf(), 1, 3600)
            .with_acquire_timeout(Duration::from_millis(100));
        let id = item_id();
        let first = service
            .ensure_remuxed(&id, &source, 12, 1, 0.0)
            .await
            .expect("first ensure");
        let RemuxTarget::Growing { handle } = first else {
            panic!("first request must grow");
        };
        started_rx.recv().await.expect("first job started");

        let started = std::time::Instant::now();
        let err = service
            .ensure_remuxed(&id, &source, 12, 1, 500.0)
            .await
            .expect_err("exhausted pool must fail bounded");
        assert!(matches!(err, RemuxError::Busy), "got {err:?}");
        assert!(started.elapsed() >= Duration::from_millis(80));
        assert!(started.elapsed() < Duration::from_secs(2));

        release.notify_waiters();
        settle(&handle).await;
        assert!(handle.succeeded());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn hung_remux_child_is_stalled_reaped_and_tombstoned() {
        let cache = tempfile::tempdir().expect("cache tempdir");
        let source_dir = tempfile::tempdir().expect("source tempdir");
        let source = source_dir.path().join("movie.mkv");
        tokio::fs::write(&source, b"source-bytes")
            .await
            .expect("write source");
        let script = write_fake_executable(
            source_dir.path(),
            "hang-remux",
            "echo 'remux-boom' >&2\nexec sleep 300",
        );
        let runner = Arc::new(
            FfmpegRemuxRunner::with_executable(script.to_string_lossy().to_string())
                .with_stall_timeout(Duration::from_millis(250)),
        );
        let service = RemuxService::with_runner(runner, cache.path().to_path_buf(), 1, 3600);
        let id = item_id();
        let target = service.remux_path(&id, 12, 1, 0.0);
        let first = service
            .ensure_remuxed(&id, &source, 12, 1, 0.0)
            .await
            .expect("ensure");
        let RemuxTarget::Growing { handle } = first else {
            panic!("first request must grow");
        };
        settle(&handle).await;
        assert!(!handle.succeeded(), "hung child must not mark success");
        assert!(
            service.is_failed(&target).await,
            "stalled remux must leave a retryable tombstone"
        );
        assert!(
            !file_exists(&target).await,
            "stalled remux must remove its partial"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn stalled_remux_runner_surfaces_bounded_stderr() {
        let dir = tempfile::tempdir().expect("tempdir");
        let source = dir.path().join("movie.mkv");
        let output = dir.path().join("out.mp4");
        tokio::fs::write(&source, b"source-bytes")
            .await
            .expect("write source");
        let script = write_fake_executable(
            dir.path(),
            "hang-remux-stderr",
            "echo 'remux-boom' >&2\nexec sleep 300",
        );
        let runner = FfmpegRemuxRunner::with_executable(script.to_string_lossy().to_string())
            .with_stall_timeout(Duration::from_millis(200));
        let err = runner
            .remux(&source, &output, 0.0, CancellationToken::new())
            .await
            .expect_err("hung child must be stalled");
        match err {
            RemuxRunError::Stalled { stderr } => assert!(
                stderr.contains("remux-boom"),
                "stalled error must carry bounded stderr, got: {stderr:?}"
            ),
            other => panic!("expected Stalled, got {other:?}"),
        }
    }
}
