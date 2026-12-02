//! Child-process lifecycle for long-lived media work.
//!
//! Every long-running ffmpeg/ffprobe child (HLS producer, remux, direct
//! transcode, downloads, probe) follows the same stop contract at shutdown:
//!
//! 1. Ask the child to stop gracefully (`SIGTERM` on Unix) and wait a bounded
//!    [`StopPolicy::grace`].
//! 2. If it has not exited, `SIGKILL` it and wait a further bounded
//!    [`StopPolicy::kill_grace`].
//! 3. If the kernel still has not reported an exit (a child stuck in
//!    uninterruptible `D` state on a hung mount), stop waiting and report
//!    [`ChildStop::Unreaped`]. Nothing in the shutdown path is allowed to wait
//!    forever.
//!
//! A reaped child's pid is returned to the OS. A child that never reaps is
//! still `SIGKILL`ed; it cannot outlive its mount once the mount recovers.

use std::process::ExitStatus;
use std::time::Duration;

use tokio::process::Child;
use tokio::time::timeout;

/// The default stop contract for long-lived media children.
///
/// Two seconds is enough for ffmpeg to flush a segment or close an MP4, and
/// one second is enough for the kernel to reap a `SIGKILL`ed process on
/// healthy storage. Both bounds are deliberately short: shutdown latency is a
/// deploy-quality property, and none of these children hold work that must be
/// finalized at exit (partial outputs are deleted by their owners).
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
    /// Build a stop policy from the two bounded waits.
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
    /// The child had already exited; its status was reaped.
    AlreadyExited(ExitStatus),
    /// The child exited within the graceful `SIGTERM` window.
    Terminated(ExitStatus),
    /// The child ignored `SIGTERM` (or it could not be delivered) and was
    /// `SIGKILL`ed; the exit status was reaped.
    Killed(ExitStatus),
    /// The child did not report an exit inside the bounded kill window — a
    /// process stuck in uninterruptible (`D`) state on a hung mount. The
    /// `SIGKILL` was delivered; a final `wait` would block forever, so the
    /// caller must not wait.
    Unreaped(String),
}

impl ChildStop {
    /// Whether the child's exit status was collected (no zombie is left).
    pub fn is_reaped(&self) -> bool {
        !matches!(self, Self::Unreaped(_))
    }

    /// The exit status, when one was collected.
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
/// Safe to call exactly once per child; a later `wait`/`try_wait` on the same
/// [`Child`] observes the reaped status. The future never waits longer than
/// [`StopPolicy::worst_case`].
pub async fn stop_child(child: &mut Child, policy: StopPolicy) -> ChildStop {
    // Already gone: collect the status (this reaps a zombie).
    match child.try_wait() {
        Ok(Some(status)) => return ChildStop::AlreadyExited(status),
        Ok(None) => {}
        // A wait error (e.g. the child handle was already reaped elsewhere) is
        // not worth another blocking wait; fall through to the kill path,
        // which tolerates ESRCH.
        Err(_) => {}
    }

    // Graceful request first. Non-Unix platforms have no SIGTERM equivalent in
    // this layer, so they go straight to `start_kill`.
    #[cfg(unix)]
    {
        if let Err(error) = request_termination(child) {
            // ESRCH = already exited between `try_wait` and the signal; the
            // bounded wait below collects it without a spurious kill.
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

    // Grace expired: escalate. `start_kill` is idempotent-ish (ESRCH is
    // ignored) and does not reap the child; the bounded wait below does.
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

    /// Spawn a `/bin/sh` child that stays alive for the test's duration. The
    /// shell loops instead of `exec`ing `sleep` so the trap it installs can
    /// actually run (many shells optimise a single trailing command into
    /// `exec`).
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

    /// Whether `pid` no longer exists (and therefore was reaped, not left as
    /// a zombie).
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
        // A child that ignores SIGTERM *and* whose SIGKILL cannot be observed
        // immediately is simulated by a tiny kill window: the call must return
        // an Unreaped result instead of hanging. (A real D-state mount cannot
        // be created in a unit test.)
        let mut child = spawn_fake_ffmpeg("trap '' TERM; while :; do sleep 0.05; done");
        let policy = StopPolicy::new(Duration::from_millis(50), Duration::from_millis(1));
        let started = Instant::now();
        let stopped = stop_child(&mut child, policy).await;
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "the stop contract is bounded even when reaping is not observed"
        );
        // Any outcome is acceptable here; the invariant is the bounded
        // duration and that the caller is never left waiting.
        let _ = stopped;
        // Do not leave the child (or a zombie) behind for the test runner.
        let _ = child.start_kill();
        let _ = child.wait().await;
    }
}
