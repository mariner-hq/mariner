//! Per-library mount health — a circuit breaker for filesystem mounts.
//!
//! Moving synchronous filesystem calls onto `spawn_blocking` (P12) stops them
//! stalling the async worker, but it does **not** bound them: a hung NFS/SMB
//! mount parks a blocking-pool thread per request, and `tokio::time::timeout`
//! cannot cancel the syscall. Enough requests against a dead mount exhaust the
//! blocking pool and the whole server degrades.
//!
//! This registry bounds the damage instead of growing the pool:
//!
//! - **Fail fast.** [`MountHealth::ensure_available`] answers from cached state
//!   and never probes. Once a library is `Offline`, requests for it are
//!   rejected immediately (the API maps that to `503 Service Unavailable`)
//!   instead of each one parking another blocking-pool thread.
//! - **Bounded probes.** At most one probe per library and two globally
//!   ([`MountHealthConfig::max_global_probes`]) can be in flight, enforced by
//!   semaphores. A probe has a timeout ([`MountHealthConfig::probe_timeout`]).
//!   Because a timeout cannot cancel an underlying blocking syscall, the permit
//!   is owned by the probe task itself and released only when the task really
//!   finishes — so a hung syscall holds one slot, never a growing pile.
//! - **No probe per request.** Probes are triggered by an explicit
//!   [`MountHealth::probe_now`] (scan start) or by a bounded background retry
//!   when a library's backoff has elapsed. A burst of requests cannot spawn a
//!   burst of probes: the per-library permit admits exactly one.
//! - **Backoff and recovery.** A failed probe opens the circuit (`Offline`) and
//!   schedules the next probe with exponential backoff. A successful retry
//!   closes it (`Healthy`) and logs the recovery.
//!
//! State transition summary:
//!
//! ```text
//! (unknown) ──probe ok──▶ Healthy ──probe err/timeout──▶ Offline
//!     │                     ▲                              │
//!     └─────────────────────┴──── background retry ok ─────┘
//!                           ▲
//!                 slow probe ┴─▶ Degraded (still serving, re-probe later)
//! ```
//!
//! [`Degraded`](MountState::Degraded) is the honest middle state: the probe
//! completed but exceeded the soft-latency threshold, so reads still work and
//! `ensure_available` keeps serving while a re-probe is scheduled. Only a
//! failed/timed-out probe opens the circuit.
//!
//! # Remaining gap (R5)
//!
//! This is the in-process mitigation, not the chaos gate. The real acceptance
//! test — a FUSE-based hung mount where a directory operation blocks in the
//! kernel while the server keeps serving every other library — is still R5.
//! The unit tests here use a fake probe; they prove the state machine and
//! bounds, not kernel-level mount behaviour.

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

/// Default probe timeout. Two seconds is long enough for a healthy local or
/// network mount to open a directory, short enough that a hung probe does not
/// own one of the two global slots for a human-noticeable time.
pub const DEFAULT_PROBE_TIMEOUT: Duration = Duration::from_secs(2);

/// A probe that takes longer than this is reported `Degraded` (slow mount) but
/// still counts as available.
pub const DEFAULT_DEGRADED_THRESHOLD: Duration = Duration::from_millis(750);

/// First retry delay after a failed probe.
pub const DEFAULT_INITIAL_BACKOFF: Duration = Duration::from_secs(5);

/// Backoff ceiling — after this, a persistently offline library is probed at
/// most once every five minutes.
pub const DEFAULT_MAX_BACKOFF: Duration = Duration::from_secs(300);

/// Global probe limit. Two slots let two independent libraries be checked
/// concurrently while a third waits for a later retry, and cap the number of
/// blocking-pool threads a dead mount can pin at two.
pub const DEFAULT_MAX_GLOBAL_PROBES: usize = 2;

/// Health states a library mount can be in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MountState {
    /// The last probe (or no probe yet) found the mount readable.
    Healthy,
    /// The mount answered, but slower than the soft threshold. Reads still
    /// proceed; a re-probe is scheduled.
    Degraded,
    /// The last probe failed or timed out — the circuit is open and requests
    /// for this library fail fast until a retry succeeds.
    Offline,
}

impl MountState {
    /// Stable string form for logs and the admin diagnostics payload.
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
    /// Hard timeout for one probe attempt.
    pub probe_timeout: Duration,
    /// A probe slower than this (but successful) marks the library `Degraded`.
    pub degraded_threshold: Duration,
    /// Delay before the first retry after a failure.
    pub initial_backoff: Duration,
    /// Maximum retry delay.
    pub max_backoff: Duration,
    /// Maximum probes in flight across all libraries.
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
    /// The probe did not finish inside [`MountHealthConfig::probe_timeout`].
    #[error("probe timed out after {0:?}")]
    TimedOut(Duration),
    /// The probe ran and reported a failure (missing path, I/O error, ...).
    #[error("{0}")]
    Failed(String),
    /// The probe task panicked. Treated as a failure — the circuit opens.
    #[error("probe task panicked")]
    Panicked,
}

/// The error returned when a library's mount is not available.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum MountError {
    /// The circuit is open for this library. Carries the cached failure reason
    /// (never a fresh syscall — the caller must fail fast).
    #[error("library {library_id} is offline: {message}")]
    Offline {
        /// The affected library.
        library_id: LibraryId,
        /// The last probe failure's message.
        message: String,
    },
}

impl MountError {
    /// The library this error refers to.
    pub fn library_id(&self) -> &LibraryId {
        match self {
            MountError::Offline { library_id, .. } => library_id,
        }
    }
}

/// One point-in-time view of a library's mount health, for diagnostics.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MountStatus {
    /// The latest state.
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

/// A snapshot of one library's health plus its id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MountSnapshot {
    /// The library.
    pub library_id: LibraryId,
    /// Its current mount status.
    pub status: MountStatus,
}

/// The probe contract. Production uses [`FilesystemProbe`]; tests inject a
/// fake that can block, fail, or count calls.
#[async_trait]
pub trait MountProbe: Send + Sync + 'static {
    /// Check whether the library's root is readable. Returning `Err` (or
    /// exceeding the timeout) opens the circuit.
    async fn probe(&self, library_id: &LibraryId) -> Result<(), MountProbeError>;
}

/// The default probe: resolve the library's root and touch the directory.
///
/// Opening a directory (and reading one entry) is the syscall that hangs on a
/// dead network mount. It goes through `tokio::fs`, so even a hung syscall only
/// parks a blocking-pool thread — and the registry's semaphores bound how many
/// of those a single mount can create.
pub struct FilesystemProbe {
    pool: SqlitePool,
}

impl FilesystemProbe {
    /// Build a probe backed by the library repository.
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
        // Reading one entry forces an actual `getdents` on the mount rather
        // than returning a cached `stat` of the root inode. `Ok(None)` (empty
        // directory) is still a healthy answer.
        entries
            .next_entry()
            .await
            .map_err(|e| MountProbeError::Failed(format!("cannot read {root:?}: {e}")))?;
        Ok(())
    }
}

/// Which library state a probe is being started for. Recorded so the state
/// update can log a recovery only when the circuit was actually open.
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

/// Shared registry internals behind one `Arc`.
struct Inner {
    config: MountHealthConfig,
    probe: Arc<dyn MountProbe>,
    /// Per-library health. `RwLock` because reads (every `ensure_available`)
    /// are far more frequent than writes (one per probe).
    states: RwLock<HashMap<LibraryId, MountStatus>>,
    /// One permit per library — at most one probe at a time for a library.
    per_library: Mutex<HashMap<LibraryId, Arc<Semaphore>>>,
    /// Bounds total concurrent probes across every library.
    global: Arc<Semaphore>,
}

/// Per-library mount health with bounded probing and a circuit breaker.
///
/// Cheap to clone (internally an `Arc`); one instance is shared by every
/// service that touches library filesystems.
#[derive(Clone)]
pub struct MountHealth {
    inner: Arc<Inner>,
}

/// The two semaphore permits a probe holds for its whole lifetime. Both are
/// released only when the probe task ends — a timed-out future does not free
/// the slot while the underlying syscall is still stuck.
struct ProbePermit {
    _library: OwnedSemaphorePermit,
    _global: OwnedSemaphorePermit,
}

impl MountHealth {
    /// Build a registry with the default filesystem probe and default tuning.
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

    /// Fail fast if the library's mount is known to be offline.
    ///
    /// Never probes synchronously: a cached `Offline` returns
    /// [`MountError::Offline`] immediately. If the retry backoff has elapsed,
    /// a single bounded background probe is scheduled — at most one per
    /// library and two globally — so request bursts can never pile up probes.
    /// An unknown library is treated as healthy (the first successful probe or
    /// the scan-start probe establishes its state).
    pub fn ensure_available(&self, library_id: &LibraryId) -> Result<(), MountError> {
        let (result, schedule) = {
            let states = self.states();
            match states.get(library_id) {
                // Never probed: optimistically healthy. Probing on the first
                // read would be exactly the per-request probe we must avoid.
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

    /// Probe now, bounded by both semaphores and the probe timeout.
    ///
    /// Used at scan start (so a scan against a dead mount fails cleanly before
    /// any work is spawned). When another probe for this library is already in
    /// flight, the call returns the cached result instead of queueing — this is
    /// the same fail-fast policy, not an unbounded wait.
    pub async fn probe_now(&self, library_id: &LibraryId) -> Result<(), MountError> {
        let Some(permit) = self.try_acquire(library_id) else {
            return self.cached_result(library_id);
        };

        let started = Instant::now();
        let outcome = self.execute_probe(library_id, permit).await;
        self.record_outcome(library_id, outcome, started.elapsed());
        self.cached_result(library_id)
    }

    /// Probe every library whose retry backoff has elapsed. Intended for a
    /// low-frequency maintenance tick; each spawn is still bounded by the two
    /// semaphores, so extra ticks are harmless.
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

    /// Whether a background probe is currently scheduled/running for the
    /// library. Diagnostic/test helper.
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

    /// Acquire both probe slots without waiting. `None` means a probe is
    /// already in flight (for this library or globally) — callers must fall
    /// back to cached state rather than queue.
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

    /// Whether the library's `next_probe_at` has elapsed. A `None` next probe
    /// on a non-healthy state is treated as due (defensive: never strand an
    /// offline library without a retry).
    fn retry_due(status: &MountStatus) -> bool {
        status.next_probe_at.is_none_or(|at| now_millis() >= at)
    }

    /// Spawn exactly one bounded background probe, if a slot is free.
    ///
    /// The permit moves into the task so it is released only when the probe
    /// really finishes. `next_probe_at` is pushed out before the spawn so a
    /// burst of `ensure_available` calls cannot request the same retry again
    /// while it is in flight.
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

    /// Run one probe with a timeout. The probe task owns the permits so a
    /// timed-out (still-stuck) syscall keeps its slot instead of freeing it.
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

    /// Test probe: counts starts, tracks in-flight/max-in-flight, and blocks
    /// on a gate until the test releases it. `succeeds` can be flipped so the
    /// same fake serves both the failure and recovery phases.
    ///
    /// The gate starts closed (zero permits). [`release`](Self::release) opens
    /// it permanently for the rest of the test, which keeps the "hung probe"
    /// scenario deterministic without sleeps racing the scheduler.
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

        // The hung probe still owns both permits (the timeout cannot cancel
        // the syscall). A follow-up request must answer from cache: no new
        // probe and no blocking wait.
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

        // Next request after the backoff: still fails fast (cached), but
        // schedules exactly one background retry.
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

        // Ten independent libraries race for the two global slots. The other
        // eight must fail fast (cached), not queue behind a permit.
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
        // The one admitted probe timed out (the gate never opened) and opens
        // the circuit; every other caller answered from cached state without
        // a second probe.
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

        // The first two probes take the two global slots and time out; every
        // later library gets the cached verdict (never queued), so only two
        // circuits are open.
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

        // Backoff (1ms) has elapsed: one sweep may retry at most the two
        // admitted slots, never the whole offline set at once.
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
