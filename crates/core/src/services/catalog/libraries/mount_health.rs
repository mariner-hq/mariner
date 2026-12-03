//! Per-library mount health — a circuit breaker for filesystem mounts.
//!
//! A hung NFS/SMB mount parks a blocking-pool thread per request and a timeout
//! cannot cancel the syscall, so enough requests against a dead mount exhaust the
//! pool. This registry bounds the damage: `ensure_available` answers from cached
//! state and never probes, probes are capped per library and globally, and a
//! failed probe opens the circuit with exponential backoff. `Degraded` means the
//! probe completed but was slow, so reads still serve while a re-probe is scheduled.

use crate::LibraryId;
use async_trait::async_trait;
use mariner_db::models::library;
use sqlx::SqlitePool;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use thiserror::Error;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

/// Two seconds: long enough for a healthy network mount to open a directory,
/// short enough that a hung probe does not hog a global slot for long.
pub const DEFAULT_PROBE_TIMEOUT: Duration = Duration::from_secs(2);

/// A successful probe slower than this is reported `Degraded` but still counts
/// as available.
pub const DEFAULT_DEGRADED_THRESHOLD: Duration = Duration::from_millis(750);

/// First retry delay after a failed probe.
pub const DEFAULT_INITIAL_BACKOFF: Duration = Duration::from_secs(5);

/// Ceiling: a persistently offline library is probed at most once every five
/// minutes.
pub const DEFAULT_MAX_BACKOFF: Duration = Duration::from_secs(300);

/// Two slots let two libraries be checked concurrently and cap the
/// blocking-pool threads a dead mount can pin at two.
pub const DEFAULT_MAX_GLOBAL_PROBES: usize = 2;

/// Health states a library mount can be in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MountState {
    Healthy,
    /// Answered, but slower than the soft threshold; reads proceed and a re-probe
    /// is scheduled.
    Degraded,
    /// The circuit is open — requests for this library fail fast until a retry
    /// succeeds.
    Offline,
}

impl MountState {
    pub fn as_str(&self) -> &'static str {
        match self {
            MountState::Healthy => "healthy",
            MountState::Degraded => "degraded",
            MountState::Offline => "offline",
        }
    }
}

/// Probe tuning. Production uses [`Default`]; tests build short durations.
#[derive(Debug, Clone)]
pub struct MountHealthConfig {
    pub probe_timeout: Duration,
    /// A probe slower than this (but successful) marks the library `Degraded`.
    pub degraded_threshold: Duration,
    pub initial_backoff: Duration,
    pub max_backoff: Duration,
    pub max_global_probes: usize,
}

impl Default for MountHealthConfig {
    fn default() -> Self {
        Self {
            probe_timeout: DEFAULT_PROBE_TIMEOUT,
            degraded_threshold: DEFAULT_DEGRADED_THRESHOLD,
            initial_backoff: DEFAULT_INITIAL_BACKOFF,
            max_backoff: DEFAULT_MAX_BACKOFF,
            max_global_probes: DEFAULT_MAX_GLOBAL_PROBES,
        }
    }
}

/// Why a probe could not confirm the mount is readable.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum MountProbeError {
    #[error("probe timed out after {0:?}")]
    TimedOut(Duration),
    /// The probe ran and reported a failure (missing path, I/O error, ...).
    #[error("{0}")]
    Failed(String),
    /// The probe task panicked. Treated as a failure — the circuit opens.
    #[error("probe task panicked")]
    Panicked,
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum MountError {
    /// The circuit is open; carries the cached failure reason, never a fresh
    /// syscall — the caller must fail fast.
    #[error("library {library_id} is offline: {message}")]
    Offline {
        library_id: LibraryId,
        /// The last probe failure's message.
        message: String,
    },
}

impl MountError {
    pub fn library_id(&self) -> &LibraryId {
        match self {
            MountError::Offline { library_id, .. } => library_id,
        }
    }
}

/// One point-in-time view of a library's mount health, for diagnostics.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MountStatus {
    pub state: MountState,
    /// The last probe failure (or slow-probe note), cleared on recovery.
    pub last_error: Option<String>,
    /// Unix milliseconds of the last completed probe.
    pub last_probe_at: Option<i64>,
    /// Unix milliseconds of the next scheduled retry, if any.
    pub next_probe_at: Option<i64>,
    /// Consecutive failed probes; drives the backoff.
    pub consecutive_failures: u32,
}

impl Default for MountStatus {
    fn default() -> Self {
        Self {
            state: MountState::Healthy,
            last_error: None,
            last_probe_at: None,
            next_probe_at: None,
            consecutive_failures: 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MountSnapshot {
    pub library_id: LibraryId,
    pub status: MountStatus,
}

/// Production uses [`FilesystemProbe`]; tests inject a fake that can block,
/// fail, or count calls.
#[async_trait]
pub trait MountProbe: Send + Sync + 'static {
    /// Returning `Err` (or exceeding the timeout) opens the circuit.
    async fn probe(&self, library_id: &LibraryId) -> Result<(), MountProbeError>;
}

/// Resolve the library's root and read one directory entry — that is the syscall
/// that hangs on a dead network mount. `tokio::fs` means a hung syscall only
/// parks a blocking-pool thread, and the registry bounds how many.
pub struct FilesystemProbe {
    pool: SqlitePool,
}

impl FilesystemProbe {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl MountProbe for FilesystemProbe {
    async fn probe(&self, library_id: &LibraryId) -> Result<(), MountProbeError> {
        let library = library::find_by_id(&self.pool, library_id.clone())
            .await
            .map_err(|e| MountProbeError::Failed(format!("library lookup failed: {e}")))?;
        if library.path.trim().is_empty() {
            return Err(MountProbeError::Failed(
                "library root path is not set".to_owned(),
            ));
        }
        let root = PathBuf::from(&library.path);
        let mut entries = tokio::fs::read_dir(&root)
            .await
            .map_err(|e| MountProbeError::Failed(format!("cannot open {root:?}: {e}")))?;
        // Reading one entry forces a real `getdents` on the mount rather than
        // returning a cached `stat` of the root inode; an empty directory is healthy.
        entries
            .next_entry()
            .await
            .map_err(|e| MountProbeError::Failed(format!("cannot read {root:?}: {e}")))?;
        Ok(())
    }
}

/// Recorded so a state update logs a recovery only when the circuit was open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PreviousState {
    Healthy,
    Degraded,
    Offline,
}

impl From<MountState> for PreviousState {
    fn from(state: MountState) -> Self {
        match state {
            MountState::Healthy => PreviousState::Healthy,
            MountState::Degraded => PreviousState::Degraded,
            MountState::Offline => PreviousState::Offline,
        }
    }
}

struct Inner {
    config: MountHealthConfig,
    probe: Arc<dyn MountProbe>,
    /// `RwLock` because reads (every `ensure_available`) far outnumber writes
    /// (one per probe).
    states: RwLock<HashMap<LibraryId, MountStatus>>,
    /// One permit per library — at most one probe at a time for a library.
    per_library: Mutex<HashMap<LibraryId, Arc<Semaphore>>>,
    global: Arc<Semaphore>,
}

/// Cheap to clone (internally an `Arc`); one instance is shared by every service
/// that touches library filesystems.
#[derive(Clone)]
pub struct MountHealth {
    inner: Arc<Inner>,
}

/// Both permits live until the probe task ends — a timed-out future does not free
/// a slot while the underlying syscall is still stuck.
struct ProbePermit {
    _library: OwnedSemaphorePermit,
    _global: OwnedSemaphorePermit,
}

impl MountHealth {
    pub fn new(pool: SqlitePool) -> Self {
        Self::with_config(pool, MountHealthConfig::default())
    }

    /// Build a registry with explicit tuning (tests shorten the durations).
    pub fn with_config(pool: SqlitePool, config: MountHealthConfig) -> Self {
        Self::with_probe(config, Arc::new(FilesystemProbe::new(pool)))
    }

    /// Build a registry around an injected probe. The primary test seam.
    pub fn with_probe(config: MountHealthConfig, probe: Arc<dyn MountProbe>) -> Self {
        Self {
            inner: Arc::new(Inner {
                global: Arc::new(Semaphore::new(config.max_global_probes.max(1))),
                config,
                probe,
                states: RwLock::new(HashMap::new()),
                per_library: Mutex::new(HashMap::new()),
            }),
        }
    }

    /// Never probes synchronously: a cached `Offline` returns immediately, and an
    /// elapsed backoff schedules a single bounded background probe (one per library,
    /// two globally). An unknown library is optimistically healthy.
    pub fn ensure_available(&self, library_id: &LibraryId) -> Result<(), MountError> {
        let (result, schedule) = {
            let states = self.states();
            match states.get(library_id) {
                // Never probed: optimistically healthy — probing here is exactly the
                // per-request probe we must avoid.
                None => (Ok(()), false),
                Some(status) => match status.state {
                    MountState::Healthy => (Ok(()), false),
                    MountState::Degraded => (Ok(()), Self::retry_due(status)),
                    MountState::Offline => (
                        Err(MountError::Offline {
                            library_id: library_id.clone(),
                            message: status
                                .last_error
                                .clone()
                                .unwrap_or_else(|| "mount probe failed".to_owned()),
                        }),
                        Self::retry_due(status),
                    ),
                },
            }
        };

        if schedule {
            self.spawn_background_probe(library_id.clone());
        }
        result
    }

    /// Used at scan start, so a scan against a dead mount fails before any work is
    /// spawned. When a probe is already in flight it returns the cached result
    /// instead of queueing — the same fail-fast policy, not an unbounded wait.
    pub async fn probe_now(&self, library_id: &LibraryId) -> Result<(), MountError> {
        let Some(permit) = self.try_acquire(library_id) else {
            return self.cached_result(library_id);
        };

        let started = Instant::now();
        let outcome = self.execute_probe(library_id, permit).await;
        self.record_outcome(library_id, outcome, started.elapsed());
        self.cached_result(library_id)
    }

    /// Low-frequency maintenance tick; extra ticks are harmless because each
    /// spawn is still bounded by the two semaphores.
    pub fn probe_due(&self) {
        let due: Vec<LibraryId> = {
            let states = self.states();
            states
                .iter()
                .filter(|(_, status)| status.state != MountState::Healthy)
                .filter(|(_, status)| Self::retry_due(status))
                .map(|(id, _)| id.clone())
                .collect()
        };
        for library_id in due {
            self.spawn_background_probe(library_id);
        }
    }

    /// Current status of one library, or `None` if it has never been probed.
    pub fn status(&self, library_id: &LibraryId) -> Option<MountStatus> {
        self.states().get(library_id).cloned()
    }

    /// Every known library's status, sorted by id for deterministic API output.
    pub fn snapshot(&self) -> Vec<MountSnapshot> {
        let states = self.states();
        let mut snapshots: Vec<MountSnapshot> = states
            .iter()
            .map(|(library_id, status)| MountSnapshot {
                library_id: library_id.clone(),
                status: status.clone(),
            })
            .collect();
        snapshots.sort_by(|a, b| a.library_id.cmp(&b.library_id));
        snapshots
    }

    /// Diagnostic/test helper: whether a background probe is scheduled or running.
    pub fn is_probing(&self, library_id: &LibraryId) -> bool {
        self.library_semaphore(library_id).available_permits() == 0
    }

    fn states(&self) -> std::sync::RwLockReadGuard<'_, HashMap<LibraryId, MountStatus>> {
        self.inner
            .states
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn states_mut(&self) -> std::sync::RwLockWriteGuard<'_, HashMap<LibraryId, MountStatus>> {
        self.inner
            .states
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn library_semaphore(&self, library_id: &LibraryId) -> Arc<Semaphore> {
        let mut map = self
            .inner
            .per_library
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        map.entry(library_id.clone())
            .or_insert_with(|| Arc::new(Semaphore::new(1)))
            .clone()
    }

    /// `None` means a probe is already in flight (for this library or globally) —
    /// callers must fall back to cached state rather than queue.
    fn try_acquire(&self, library_id: &LibraryId) -> Option<ProbePermit> {
        let library = self
            .library_semaphore(library_id)
            .try_acquire_owned()
            .ok()?;
        let global = self.inner.global.clone().try_acquire_owned().ok()?;
        Some(ProbePermit {
            _library: library,
            _global: global,
        })
    }

    /// A `None` next probe on a non-healthy state counts as due, so an offline
    /// library is never stranded without a retry.
    fn retry_due(status: &MountStatus) -> bool {
        status.next_probe_at.is_none_or(|at| now_millis() >= at)
    }

    /// The permit moves into the task so it is released only when the probe really
    /// finishes. `next_probe_at` is pushed out before the spawn so a burst of
    /// `ensure_available` calls cannot request the same retry twice.
    fn spawn_background_probe(&self, library_id: LibraryId) {
        let Some(permit) = self.try_acquire(&library_id) else {
            return;
        };

        if let Some(status) = self.states_mut().get_mut(&library_id) {
            status.next_probe_at = Some(
                now_millis()
                    + i64::try_from(self.inner.config.probe_timeout.as_millis())
                        .unwrap_or(i64::MAX),
            );
        }

        let this = self.clone();
        tokio::spawn(async move {
            let started = Instant::now();
            let outcome = this.execute_probe(&library_id, permit).await;
            this.record_outcome(&library_id, outcome, started.elapsed());
        });
    }

    /// The probe task owns the permits so a timed-out (still-stuck) syscall keeps
    /// its slot instead of freeing it.
    async fn execute_probe(
        &self,
        library_id: &LibraryId,
        permit: ProbePermit,
    ) -> Result<(), MountProbeError> {
        let probe = self.inner.probe.clone();
        let id = library_id.clone();
        let timeout = self.inner.config.probe_timeout;
        let task = tokio::spawn(async move {
            let _permit = permit;
            probe.probe(&id).await
        });

        match tokio::time::timeout(timeout, task).await {
            Ok(Ok(result)) => result,
            Ok(Err(_join_error)) => Err(MountProbeError::Panicked),
            Err(_elapsed) => Err(MountProbeError::TimedOut(timeout)),
        }
    }

    fn record_outcome(
        &self,
        library_id: &LibraryId,
        outcome: Result<(), MountProbeError>,
        elapsed: Duration,
    ) {
        let now = now_millis();
        let mut states = self.states_mut();
        let status = states.entry(library_id.clone()).or_default();
        let previous = PreviousState::from(status.state);
        status.last_probe_at = Some(now);

        match outcome {
            Ok(()) if elapsed >= self.inner.config.degraded_threshold => {
                status.state = MountState::Degraded;
                status.consecutive_failures = 0;
                status.last_error = Some(format!(
                    "probe completed slowly ({elapsed:?}, soft threshold {:?})",
                    self.inner.config.degraded_threshold
                ));
                status.next_probe_at =
                    Some(now + duration_millis(self.inner.config.initial_backoff));
                tracing::warn!(
                    library_id = %library_id,
                    elapsed_ms = elapsed.as_millis(),
                    "library mount is degraded — slow probe, re-probe scheduled"
                );
            }
            Ok(()) => {
                status.state = MountState::Healthy;
                status.consecutive_failures = 0;
                status.last_error = None;
                status.next_probe_at = None;
                if previous != PreviousState::Healthy {
                    tracing::info!(
                        library_id = %library_id,
                        "library mount recovered — circuit closed"
                    );
                }
            }
            Err(error) => {
                status.consecutive_failures = status.consecutive_failures.saturating_add(1);
                let backoff = self.backoff_for(status.consecutive_failures);
                status.state = MountState::Offline;
                status.last_error = Some(error.to_string());
                status.next_probe_at = Some(now + duration_millis(backoff));
                tracing::warn!(
                    library_id = %library_id,
                    error = %error,
                    consecutive_failures = status.consecutive_failures,
                    retry_in_ms = backoff.as_millis(),
                    "library mount offline — circuit open"
                );
            }
        }
    }

    /// Cached verdict for `probe_now` when a probe is already running.
    fn cached_result(&self, library_id: &LibraryId) -> Result<(), MountError> {
        let states = self.states();
        match states.get(library_id) {
            Some(status) if status.state == MountState::Offline => Err(MountError::Offline {
                library_id: library_id.clone(),
                message: status
                    .last_error
                    .clone()
                    .unwrap_or_else(|| "mount probe failed".to_owned()),
            }),
            _ => Ok(()),
        }
    }

    fn backoff_for(&self, consecutive_failures: u32) -> Duration {
        let exponent = consecutive_failures.saturating_sub(1).min(31);
        let factor = 1u32 << exponent;
        self.inner
            .config
            .initial_backoff
            .saturating_mul(factor)
            .min(self.inner.config.max_backoff)
    }
}

fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

fn duration_millis(duration: Duration) -> i64 {
    i64::try_from(duration.as_millis()).unwrap_or(i64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    /// Counts starts and in-flight probes and blocks on a gate until the test
    /// releases it; `succeeds` flips so one fake serves both failure and recovery.
    /// The gate starts closed, which keeps the hung-probe case deterministic.
    struct GatedProbe {
        started: AtomicUsize,
        finished: AtomicUsize,
        in_flight: AtomicUsize,
        max_in_flight: AtomicUsize,
        succeeds: AtomicBool,
        gate: Arc<Semaphore>,
    }

    impl GatedProbe {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                started: AtomicUsize::new(0),
                finished: AtomicUsize::new(0),
                in_flight: AtomicUsize::new(0),
                max_in_flight: AtomicUsize::new(0),
                succeeds: AtomicBool::new(false),
                gate: Arc::new(Semaphore::new(0)),
            })
        }

        fn set_succeeds(&self, succeeds: bool) {
            self.succeeds.store(succeeds, Ordering::SeqCst);
        }

        /// Open the gate for every blocked (and future) probe, then wait until
        /// each started probe has finished.
        async fn release(&self) {
            self.gate.add_permits(10_000);
            self.wait_idle().await;
        }

        async fn wait_idle(&self) {
            for _ in 0..1_000 {
                if self.in_flight.load(Ordering::SeqCst) == 0 {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
            panic!("probe tasks did not finish within the test window");
        }
    }

    #[async_trait]
    impl MountProbe for GatedProbe {
        async fn probe(&self, _library_id: &LibraryId) -> Result<(), MountProbeError> {
            self.started.fetch_add(1, Ordering::SeqCst);
            let current = self.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
            self.max_in_flight.fetch_max(current, Ordering::SeqCst);
            let _permit = self
                .gate
                .acquire()
                .await
                .map_err(|_| MountProbeError::Failed("gate closed".to_owned()))?;
            self.in_flight.fetch_sub(1, Ordering::SeqCst);
            self.finished.fetch_add(1, Ordering::SeqCst);
            if self.succeeds.load(Ordering::SeqCst) {
                Ok(())
            } else {
                Err(MountProbeError::Failed("simulated EIO".to_owned()))
            }
        }
    }

    fn test_config() -> MountHealthConfig {
        MountHealthConfig {
            probe_timeout: Duration::from_millis(40),
            degraded_threshold: Duration::from_millis(30),
            initial_backoff: Duration::from_secs(60),
            max_backoff: Duration::from_secs(60),
            max_global_probes: 2,
        }
    }

    async fn wait_for_state(health: &MountHealth, id: &LibraryId, want: MountState) {
        for _ in 0..500 {
            if health.status(id).is_some_and(|status| status.state == want) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        panic!(
            "library {id} never reached {want:?}; last status: {:?}",
            health.status(id)
        );
    }

    #[tokio::test]
    async fn timed_out_probe_opens_circuit_and_follow_up_fails_without_probing() {
        let probe = GatedProbe::new();
        let health = MountHealth::with_probe(test_config(), probe.clone());
        let library = LibraryId::new();

        let first = health.probe_now(&library).await;
        assert!(matches!(first, Err(MountError::Offline { .. })));
        let status = health.status(&library).expect("status recorded");
        assert_eq!(status.state, MountState::Offline);
        assert!(
            status
                .last_error
                .as_deref()
                .is_some_and(|message| message.contains("timed out"))
        );
        assert!(status.next_probe_at.is_some());
        assert_eq!(probe.started.load(Ordering::SeqCst), 1);

        // The hung probe still owns both permits (the timeout cannot cancel the
        // syscall), so a follow-up request must answer from cache — no new probe,
        // no blocking wait.
        let started = Instant::now();
        let cached = health.ensure_available(&library);
        assert!(matches!(cached, Err(MountError::Offline { .. })));
        assert!(
            started.elapsed() < Duration::from_millis(20),
            "ensure_available must not wait on the mount"
        );
        assert_eq!(
            probe.started.load(Ordering::SeqCst),
            1,
            "a failed library must not be probed per request"
        );

        probe.release().await;
    }

    #[tokio::test]
    async fn backoff_is_respected_before_scheduling_a_retry() {
        let probe = GatedProbe::new();
        let health = MountHealth::with_probe(test_config(), probe.clone());
        let library = LibraryId::new();

        assert!(health.probe_now(&library).await.is_err());
        probe.release().await;

        // Backoff is 60s, so many requests must not schedule a retry.
        for _ in 0..20 {
            let _ = health.ensure_available(&library);
        }
        assert_eq!(probe.started.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn successful_background_retry_closes_the_circuit() {
        let probe = GatedProbe::new();
        let mut config = test_config();
        config.initial_backoff = Duration::from_millis(20);
        config.max_backoff = Duration::from_millis(20);
        let health = MountHealth::with_probe(config, probe.clone());
        let library = LibraryId::new();

        assert!(health.probe_now(&library).await.is_err());
        assert_eq!(health.status(&library).unwrap().state, MountState::Offline);
        probe.release().await;

        // Next request after the backoff: still fails fast (cached) but schedules
        // exactly one background retry.
        tokio::time::sleep(Duration::from_millis(30)).await;
        probe.set_succeeds(true);
        let result = health.ensure_available(&library);
        assert!(matches!(result, Err(MountError::Offline { .. })));

        wait_for_state(&health, &library, MountState::Healthy).await;
        assert!(health.ensure_available(&library).is_ok());
        assert_eq!(
            probe.finished.load(Ordering::SeqCst),
            2,
            "one failed probe + one successful retry"
        );
        assert_eq!(health.status(&library).unwrap().consecutive_failures, 0);
        assert!(health.status(&library).unwrap().last_error.is_none());
    }

    #[tokio::test]
    async fn probe_concurrency_is_capped_globally() {
        let probe = GatedProbe::new();
        let mut config = test_config();
        config.probe_timeout = Duration::from_millis(200);
        config.degraded_threshold = Duration::from_millis(150);
        let health = MountHealth::with_probe(config, probe.clone());

        // Ten independent libraries race for the two global slots; the other eight
        // must fail fast (cached), not queue behind a permit.
        let libraries: Vec<LibraryId> = (0..10).map(|_| LibraryId::new()).collect();
        let calls = libraries.iter().map(|library| {
            let health = health.clone();
            let library = library.clone();
            async move { health.probe_now(&library).await }
        });
        let results = futures_util::future::join_all(calls).await;

        assert_eq!(
            probe.started.load(Ordering::SeqCst),
            2,
            "exactly the global cap may start; the rest must not queue"
        );
        assert_eq!(
            probe.in_flight.load(Ordering::SeqCst),
            2,
            "the two admitted probes stay in flight until released"
        );
        assert!(
            probe.max_in_flight.load(Ordering::SeqCst) <= 2,
            "global cap violated"
        );
        assert!(
            results.iter().filter(|result| result.is_ok()).count() >= 8,
            "libraries without a probe slot fall back to cached state"
        );

        probe.release().await;
    }

    #[tokio::test]
    async fn probe_concurrency_is_capped_per_library() {
        let probe = GatedProbe::new();
        let health = MountHealth::with_probe(test_config(), probe.clone());
        let single = LibraryId::new();

        let calls = (0..10).map(|_| {
            let health = health.clone();
            let single = single.clone();
            async move { health.probe_now(&single).await }
        });
        let results = futures_util::future::join_all(calls).await;

        assert_eq!(
            probe.started.load(Ordering::SeqCst),
            1,
            "one probe per library at a time"
        );
        assert_eq!(probe.max_in_flight.load(Ordering::SeqCst), 1);
        // The one admitted probe timed out (the gate never opened) and opened the
        // circuit; every other caller answered from cache, without a second probe.
        assert_eq!(results.iter().filter(|result| result.is_err()).count(), 1);
        assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 9);

        probe.release().await;
    }

    #[tokio::test]
    async fn due_sweep_retries_never_exceed_the_global_cap() {
        let probe = GatedProbe::new();
        let mut config = test_config();
        config.initial_backoff = Duration::from_millis(1);
        config.max_backoff = Duration::from_millis(1);
        let health = MountHealth::with_probe(config, probe.clone());

        // The first two probes take the two global slots and time out; every later
        // library gets the cached verdict (never queued), so only two circuits open.
        let libraries: Vec<LibraryId> = (0..8).map(|_| LibraryId::new()).collect();
        for library in &libraries {
            let _ = health.probe_now(library).await;
        }
        assert_eq!(
            health
                .snapshot()
                .iter()
                .filter(|snapshot| snapshot.status.state == MountState::Offline)
                .count(),
            2
        );
        probe.release().await;

        // Backoff (1ms) has elapsed: one sweep may retry at most the two admitted
        // slots, never the whole offline set at once.
        tokio::time::sleep(Duration::from_millis(5)).await;
        probe.started.store(0, Ordering::SeqCst);
        probe.max_in_flight.store(0, Ordering::SeqCst);
        health.probe_due();
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(
            probe.started.load(Ordering::SeqCst) <= 2,
            "a sweep must not spawn more than the global cap, saw {}",
            probe.started.load(Ordering::SeqCst)
        );
        assert!(probe.max_in_flight.load(Ordering::SeqCst) <= 2);

        probe.release().await;
    }

    #[tokio::test]
    async fn slow_probe_is_degraded_but_still_serves() {
        let probe = GatedProbe::new();
        let mut config = test_config();
        config.probe_timeout = Duration::from_secs(5);
        config.degraded_threshold = Duration::from_millis(1);
        let health = MountHealth::with_probe(config, probe.clone());
        let library = LibraryId::new();

        probe.set_succeeds(true);
        let call = {
            let health = health.clone();
            let library = library.clone();
            tokio::spawn(async move { health.probe_now(&library).await })
        };
        tokio::time::sleep(Duration::from_millis(10)).await;
        probe.release().await;
        assert!(call.await.unwrap().is_ok());

        let status = health.status(&library).expect("status recorded");
        assert_eq!(status.state, MountState::Degraded);
        assert!(health.ensure_available(&library).is_ok());
    }
}
