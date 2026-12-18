//! Child-process lifecycle for long-lived media work.
//!
//! Every long-running ffmpeg/ffprobe child (HLS, remux, transcode, downloads,
//! probe) follows one stop contract at shutdown: `SIGTERM` and wait a bounded
//! [`StopPolicy::grace`], then `SIGKILL` and wait a bounded
//! [`StopPolicy::kill_grace`]. If the kernel still reports no exit (a child stuck
//! in uninterruptible `D` state on a hung mount), stop waiting and report
//! [`ChildStop::Unreaped`] — nothing in the shutdown path may wait forever. Such
//! a child is still `SIGKILL`ed and cannot outlive its mount.

use std::process::ExitStatus;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::io::AsyncReadExt;
use tokio::process::Child;
use tokio::time::timeout;

/// The default stop contract for long-lived media children: two seconds lets
/// ffmpeg flush a segment or close an MP4, one second is enough for the kernel to
/// reap a `SIGKILL`ed process on healthy storage. Both are deliberately short —
/// no child holds work that must be finalised (owners delete partial outputs).
pub const DEFAULT_STOP_POLICY: StopPolicy =
    StopPolicy::new(Duration::from_secs(2), Duration::from_secs(1));

/// How long a child gets to honour `SIGTERM`, then `SIGKILL`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StopPolicy {
    /// Wait this long for the child to exit after `SIGTERM`.
    pub grace: Duration,
    /// Wait this long after `SIGKILL` for the kernel to reap the child.
    pub kill_grace: Duration,
}

impl StopPolicy {
    pub const fn new(grace: Duration, kill_grace: Duration) -> Self {
        Self { grace, kill_grace }
    }

    /// The worst-case wall-clock time [`stop_child`] can spend on one child.
    pub const fn worst_case(&self) -> Duration {
        self.grace.saturating_add(self.kill_grace)
    }
}

impl Default for StopPolicy {
    fn default() -> Self {
        DEFAULT_STOP_POLICY
    }
}

/// The outcome of asking a child to stop.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChildStop {
    AlreadyExited(ExitStatus),
    /// The child exited within the graceful `SIGTERM` window.
    Terminated(ExitStatus),
    /// The child ignored `SIGTERM` (or it could not be delivered) and was
    /// `SIGKILL`ed; the exit status was reaped.
    Killed(ExitStatus),
    /// No exit was reported inside the bounded kill window — a process stuck in
    /// uninterruptible (`D`) state on a hung mount. A final `wait` would block
    /// forever, so the caller must not wait.
    Unreaped(String),
}

impl ChildStop {
    /// Whether the exit status was collected (no zombie left).
    pub fn is_reaped(&self) -> bool {
        !matches!(self, Self::Unreaped(_))
    }

    pub fn status(&self) -> Option<ExitStatus> {
        match self {
            Self::AlreadyExited(status) | Self::Terminated(status) | Self::Killed(status) => {
                Some(*status)
            }
            Self::Unreaped(_) => None,
        }
    }
}

/// Ask `child` to stop, then guarantee it is either reaped or bounded.
///
/// Safe to call exactly once per child; a later `wait`/`try_wait` sees the reaped
/// status. The future never waits longer than [`StopPolicy::worst_case`].
pub async fn stop_child(child: &mut Child, policy: StopPolicy) -> ChildStop {
    // Already gone: collect the status (this reaps a zombie).
    match child.try_wait() {
        Ok(Some(status)) => return ChildStop::AlreadyExited(status),
        Ok(None) => {}
        // A wait error (e.g. the handle was already reaped elsewhere) is not worth
        // another blocking wait; fall through to the kill path, which tolerates
        // ESRCH.
        Err(_) => {}
    }

    // Graceful request first. Non-Unix platforms have no SIGTERM equivalent here,
    // so they go straight to `start_kill`.
    #[cfg(unix)]
    {
        if let Err(error) = request_termination(child) {
            // ESRCH = already exited between `try_wait` and the signal; the bounded
            // wait below collects it without a spurious kill.
            if error.raw_os_error() != Some(libc::ESRCH) {
                tracing::debug!(error = %error, "SIGTERM to media child failed; killing");
                let _ = child.start_kill();
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = child.start_kill();
    }

    match timeout(policy.grace, child.wait()).await {
        Ok(Ok(status)) => return ChildStop::Terminated(status),
        Ok(Err(error)) => {
            return ChildStop::Unreaped(format!("child wait failed: {error}"));
        }
        Err(_) => {}
    }

    // Grace expired: escalate. `start_kill` ignores ESRCH and does not reap; the
    // bounded wait below does.
    if let Err(error) = child.start_kill() {
        tracing::debug!(error = %error, "SIGKILL to media child failed");
    }
    match timeout(policy.kill_grace, child.wait()).await {
        Ok(Ok(status)) => ChildStop::Killed(status),
        Ok(Err(error)) => ChildStop::Unreaped(format!("child wait failed: {error}")),
        Err(_) => ChildStop::Unreaped(format!(
            "child did not exit within {} ms of SIGKILL (stuck in D state?)",
            policy.kill_grace.as_millis()
        )),
    }
}

/// Maximum retained tail of a child's stderr diagnostics.
pub const STDERR_TAIL_CAP: usize = 8 * 1024;

/// How long to wait for the stderr drain task to reach EOF after a child exits.
pub const STDERR_SETTLE_TIMEOUT: Duration = Duration::from_secs(2);

struct StderrCapture {
    tail: String,
    done: bool,
}

/// The bounded tail of one child's stderr, drained continuously so a chatty
/// child can never block on a full pipe and long-running processes do not grow
/// memory without bound.
#[derive(Clone)]
pub struct StderrHandle {
    capture: Arc<tokio::sync::Mutex<StderrCapture>>,
}

impl Default for StderrHandle {
    fn default() -> Self {
        Self {
            // A handle with no drain task is already settled; otherwise
            // `tail_settled` would spin until its deadline on pipe-less fallback
            // paths.
            capture: Arc::new(tokio::sync::Mutex::new(StderrCapture {
                tail: String::new(),
                done: true,
            })),
        }
    }
}

impl std::fmt::Debug for StderrHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StderrHandle").finish_non_exhaustive()
    }
}

impl StderrHandle {
    /// Drain `reader` on a background task, retaining only the last
    /// [`STDERR_TAIL_CAP`] bytes once the pipe closes.
    pub fn spawn<R>(mut reader: R) -> Self
    where
        R: tokio::io::AsyncRead + Unpin + Send + 'static,
    {
        let handle = Self {
            capture: Arc::new(tokio::sync::Mutex::new(StderrCapture {
                tail: String::new(),
                done: false,
            })),
        };
        let capture = handle.capture.clone();
        tokio::spawn(async move {
            let mut buf = [0u8; 4096];
            let mut bytes: Vec<u8> = Vec::new();
            loop {
                match reader.read(&mut buf).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        bytes.extend_from_slice(&buf[..n]);
                        // Trim the tail amortized once per cap of growth instead of
                        // memmoving on every read. `-loglevel error` writes almost
                        // nothing anyway.
                        if bytes.len() > STDERR_TAIL_CAP * 2 {
                            bytes.drain(..bytes.len() - STDERR_TAIL_CAP);
                        }
                    }
                }
            }
            if bytes.len() > STDERR_TAIL_CAP {
                bytes.drain(..bytes.len() - STDERR_TAIL_CAP);
            }
            let mut capture = capture.lock().await;
            capture.tail = String::from_utf8_lossy(&bytes).into_owned();
            capture.done = true;
        });
        handle
    }

    /// The tail captured so far. Empty when the process has written nothing.
    pub async fn tail(&self) -> String {
        self.capture.lock().await.tail.clone()
    }

    /// The stderr tail once the drain reaches EOF, bounded by `timeout` — a
    /// just-exited process flushes immediately, but the task may not have been
    /// scheduled yet.
    pub async fn tail_settled(&self, timeout: Duration) -> String {
        let deadline = Instant::now() + timeout;
        loop {
            {
                let capture = self.capture.lock().await;
                if capture.done || Instant::now() >= deadline {
                    return capture.tail.clone();
                }
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }
}

/// Child CPU time (`utime + stime` in clock ticks) from Linux `/proc`. `None`
/// means the platform or process cannot supply a reliable reading; the stall
/// watchdog then fails safe instead of using output-only evidence.
pub async fn child_cpu_ticks(pid: u32) -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
        let stat = tokio::fs::read_to_string(format!("/proc/{pid}/stat"))
            .await
            .ok()?;
        let (_, after_comm) = stat.rsplit_once(')')?;
        let fields: Vec<&str> = after_comm.split_whitespace().collect();
        // after_comm starts at field 3 (state); utime is field 14 (index 11),
        // stime is field 15 (index 12).
        let utime = fields.get(11)?.parse::<u64>().ok()?;
        let stime = fields.get(12)?.parse::<u64>().ok()?;
        Some(utime.saturating_add(stime))
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = pid;
        None
    }
}

/// Two-signal stall tracking shared by every long-lived media producer.
///
/// A producer is considered stalled only when both its output progress and its
/// child CPU ticks stay flat for the full timeout. If CPU ticks are unavailable
/// the tracker fails safe (`None` resets tracking) rather than reaping on
/// output-only evidence.
pub struct StallTracker<O> {
    timeout: Duration,
    last_output: Option<O>,
    last_cpu_ticks: Option<u64>,
    flat_since: Option<Instant>,
}

impl<O: PartialEq> StallTracker<O> {
    pub fn new(timeout: Duration) -> Self {
        Self {
            timeout,
            last_output: None,
            last_cpu_ticks: None,
            flat_since: None,
        }
    }

    /// A poll cadence that notices a stall promptly without busy-waking: a
    /// tenth of the timeout, clamped to 100 ms–5 seconds.
    pub fn poll_interval(timeout: Duration) -> Duration {
        (timeout / 10).clamp(Duration::from_millis(100), Duration::from_secs(5))
    }

    /// Clear tracking (for a paused/completed/unavailable baseline).
    pub fn reset(&mut self) {
        self.last_output = None;
        self.last_cpu_ticks = None;
        self.flat_since = None;
    }

    /// Record one observation. Returns `true` once both signals have been flat
    /// for the configured timeout.
    pub fn observe(&mut self, now: Instant, output: O, cpu_ticks: Option<u64>) -> bool {
        let Some(cpu) = cpu_ticks else {
            self.reset();
            return false;
        };
        match (&self.last_output, self.last_cpu_ticks) {
            (Some(last_output), Some(last_cpu)) if *last_output == output && last_cpu == cpu => {
                self.flat_since
                    .is_some_and(|since| now.duration_since(since) >= self.timeout)
            }
            _ => {
                self.last_output = Some(output);
                self.last_cpu_ticks = Some(cpu);
                self.flat_since = Some(now);
                false
            }
        }
    }
}

/// Send `SIGTERM` to the child's process id.
#[cfg(unix)]
fn request_termination(child: &Child) -> std::io::Result<()> {
    let Some(pid) = child.id() else {
        // No pid means the child was already reaped.
        return Ok(());
    };
    // SAFETY: `pid` is this handle's own spawned child; `kill` is
    // async-signal-safe, touches no caller memory, and SIGTERM is a valid
    // signal constant. ESRCH (already exited) is handled by the caller.
    let rc = unsafe { libc::kill(pid as i32, libc::SIGTERM) };
    if rc == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Stdio;
    use std::time::Instant;

    /// Spawn a `/bin/sh` child that outlives the test. The shell loops instead of
    /// `exec`ing `sleep` so the trap it installs can actually run (many shells
    /// optimise a single trailing command into `exec`).
    fn spawn_fake_ffmpeg(body: &str) -> Child {
        tokio::process::Command::new("/bin/sh")
            .arg("-c")
            .arg(body)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .expect("spawn fake ffmpeg")
    }

    /// Whether `pid` no longer exists (and was therefore reaped, not left as a
    /// zombie).
    #[cfg(unix)]
    fn pid_is_gone(pid: u32) -> bool {
        // SAFETY: probe signal 0 against a pid we spawned; no signal is sent.
        let rc = unsafe { libc::kill(pid as i32, 0) };
        rc != 0
    }

    #[tokio::test]
    async fn already_exited_child_is_reported_without_signalling() {
        let mut child = tokio::process::Command::new("/bin/sh")
            .arg("-c")
            .arg("exit 0")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn");
        // Let it exit; `try_wait` inside `stop_child` reaps it.
        tokio::time::sleep(Duration::from_millis(50)).await;
        let stopped = stop_child(&mut child, DEFAULT_STOP_POLICY).await;
        assert!(
            matches!(stopped, ChildStop::AlreadyExited(_)),
            "an exited child must not be signalled: {stopped:?}"
        );
        assert!(stopped.is_reaped());
    }

    #[tokio::test]
    async fn sigterm_terminates_a_cooperative_child_within_the_grace() {
        let mut child = spawn_fake_ffmpeg("trap 'exit 0' TERM; while :; do sleep 0.05; done");
        let pid = child.id().expect("child pid");
        tokio::time::sleep(Duration::from_millis(50)).await;

        let started = Instant::now();
        let stopped = stop_child(&mut child, DEFAULT_STOP_POLICY).await;

        assert!(
            matches!(stopped, ChildStop::Terminated(_)),
            "a cooperative child exits on SIGTERM: {stopped:?}"
        );
        assert!(
            started.elapsed() < DEFAULT_STOP_POLICY.grace + Duration::from_millis(500),
            "SIGTERM stop must not wait out the kill window"
        );
        #[cfg(unix)]
        assert!(pid_is_gone(pid), "the child was reaped (no zombie left)");
    }

    #[tokio::test]
    async fn sigterm_ignoring_child_is_sigkilled_and_reaped() {
        // `trap '' TERM` makes the shell ignore SIGTERM entirely.
        let mut child = spawn_fake_ffmpeg("trap '' TERM; while :; do sleep 0.05; done");
        let pid = child.id().expect("child pid");
        tokio::time::sleep(Duration::from_millis(100)).await;

        let policy = StopPolicy::new(Duration::from_millis(150), Duration::from_secs(2));
        let started = Instant::now();
        let stopped = stop_child(&mut child, policy).await;

        assert!(
            matches!(stopped, ChildStop::Killed(_)),
            "SIGTERM-ignoring child must be SIGKILLed: {stopped:?}"
        );
        assert!(
            started.elapsed() >= policy.grace,
            "the graceful window is respected before SIGKILL"
        );
        assert!(
            started.elapsed() < policy.worst_case() + Duration::from_millis(500),
            "the kill window is bounded"
        );
        #[cfg(unix)]
        assert!(pid_is_gone(pid), "the SIGKILLed child was reaped");
    }

    #[tokio::test]
    async fn stop_child_never_waits_past_the_policy_on_a_stuck_child() {
        // A child that ignores SIGTERM *and* whose SIGKILL cannot be observed is
        // simulated with a tiny kill window: the call must return `Unreaped` rather
        // than hang. (A real D-state mount cannot be created in a unit test.)
        let mut child = spawn_fake_ffmpeg("trap '' TERM; while :; do sleep 0.05; done");
        let policy = StopPolicy::new(Duration::from_millis(50), Duration::from_millis(1));
        let started = Instant::now();
        let stopped = stop_child(&mut child, policy).await;
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "the stop contract is bounded even when reaping is not observed"
        );
        // Any outcome is acceptable; the invariant is the bounded duration and
        // that the caller is never left waiting.
        let _ = stopped;
        // Do not leave the child (or a zombie) behind for the test runner.
        let _ = child.start_kill();
        let _ = child.wait().await;
    }
    #[tokio::test]
    async fn stderr_handle_keeps_a_bounded_tail() {
        let mut data = vec![b'a'; STDERR_TAIL_CAP * 2];
        data.extend_from_slice(b"last-line");
        let handle = StderrHandle::spawn(std::io::Cursor::new(data));
        let tail = handle.tail_settled(STDERR_SETTLE_TIMEOUT).await;
        assert_eq!(tail.len(), STDERR_TAIL_CAP);
        assert!(tail.ends_with("last-line"));
    }

    #[tokio::test]
    async fn stderr_handle_trims_between_cap_and_twice_cap_at_eof() {
        let mut data = vec![b'a'; STDERR_TAIL_CAP + 100];
        data.extend_from_slice(b"last-line");
        let handle = StderrHandle::spawn(std::io::Cursor::new(data));
        let tail = handle.tail_settled(STDERR_SETTLE_TIMEOUT).await;
        assert_eq!(tail.len(), STDERR_TAIL_CAP);
        assert!(tail.ends_with("last-line"));
    }

    #[tokio::test]
    async fn default_stderr_handle_is_already_settled() {
        let handle = StderrHandle::default();
        let started = Instant::now();
        let tail = tokio::time::timeout(
            Duration::from_millis(100),
            handle.tail_settled(Duration::from_secs(5)),
        )
        .await
        .expect("a pipe-less handle must not spin until its deadline");
        assert!(tail.is_empty());
        assert!(started.elapsed() < Duration::from_millis(100));
    }

    #[tokio::test]
    async fn child_cpu_ticks_reads_self_on_linux() {
        #[cfg(target_os = "linux")]
        {
            let ticks = child_cpu_ticks(std::process::id()).await;
            assert!(
                ticks.is_some(),
                "Linux /proc must expose the process CPU ticks"
            );
        }
    }

    #[test]
    fn stall_tracker_requires_both_signals_flat_for_the_timeout() {
        let timeout = Duration::from_secs(10);
        let start = Instant::now();
        let mut tracker = StallTracker::<u64>::new(timeout);
        assert!(!tracker.observe(start, 1, Some(5)));
        assert!(!tracker.observe(start + Duration::from_secs(5), 1, Some(5)));
        // CPU progress resets the flat window.
        assert!(!tracker.observe(start + Duration::from_secs(9), 1, Some(6)));
        assert!(!tracker.observe(start + Duration::from_secs(9), 1, Some(6)));
        assert!(tracker.observe(start + Duration::from_secs(19), 1, Some(6)));
        // Missing CPU ticks fail safe.
        assert!(!tracker.observe(start + Duration::from_secs(30), 1, None));
        assert!(!tracker.observe(start + Duration::from_secs(40), 1, Some(6)));
    }
}
