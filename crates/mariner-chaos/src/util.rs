//! Small, dependency-free helpers shared by the chaos scenarios.

use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::{ChaosError, ChaosResult};

/// Return `Err(ChaosError::Contract)` unless `condition` holds.
///
/// Scenarios use this instead of `assert!` so the binary reports a failed
/// scenario rather than panicking (and so clippy's no-panic rule stays green
/// outside tests).
pub fn ensure(condition: bool, message: impl Into<String>) -> ChaosResult<()> {
    if condition {
        Ok(())
    } else {
        Err(ChaosError::Contract(message.into()))
    }
}

/// Poll `predicate` until it returns `true` or `timeout` elapses.
pub async fn wait_until<F, Fut>(timeout: Duration, mut predicate: F) -> ChaosResult<()>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = bool>,
{
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        if predicate().await {
            return Ok(());
        }
        if tokio::time::Instant::now() >= deadline {
            return Err(ChaosError::Contract(format!(
                "condition did not hold within {} ms",
                timeout.as_millis()
            )));
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Wait until `path` exists.
pub async fn wait_for_path(path: &Path, timeout: Duration) -> ChaosResult<()> {
    let owned = path.to_path_buf();
    wait_until(timeout, || {
        let path = owned.clone();
        async move { tokio::fs::try_exists(path).await.unwrap_or(false) }
    })
    .await
    .map_err(|_| {
        ChaosError::Contract(format!(
            "timed out waiting for {} to appear",
            path.display()
        ))
    })
}

/// Whether a process with `pid` still exists (including a not-yet-reaped
/// zombie). Only pids this harness spawned are ever probed.
#[cfg(unix)]
pub fn pid_alive(pid: u32) -> bool {
    // SAFETY: signal 0 performs existence/permission checking only; it
    // sends no signal and touches no caller memory. `pid` came from a child
    // this harness spawned.
    unsafe { libc::kill(pid as i32, 0) == 0 }
}

/// Poll until the kernel reports `pid` gone.
pub async fn wait_for_pid_gone(pid: u32, timeout: Duration) -> ChaosResult<()> {
    wait_until(timeout, || {
        let alive = pid_alive(pid);
        async move { !alive }
    })
    .await
    .map_err(|_| {
        ChaosError::Contract(format!(
            "process {pid} was still alive after {} ms",
            timeout.as_millis()
        ))
    })
}

/// Read a pid file written by a fake ffmpeg script.
pub fn read_pid(path: &Path) -> ChaosResult<u32> {
    let raw = std::fs::read_to_string(path)?;
    raw.trim().parse::<u32>().map_err(|error| {
        ChaosError::Contract(format!("invalid pid file {}: {error}", path.display()))
    })
}

/// Number of file descriptors the process currently holds (Linux `/proc`).
pub fn count_open_fds() -> ChaosResult<usize> {
    let entries = std::fs::read_dir("/proc/self/fd")?;
    Ok(entries.filter_map(Result::ok).count())
}

/// The remux cache key components `(size, mtime_secs)` for `path`.
pub fn source_key(path: &Path) -> ChaosResult<(u64, i64)> {
    let metadata = std::fs::metadata(path)?;
    let mtime_secs = metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|delta| delta.as_secs().min(i64::MAX as u64) as i64)
        .unwrap_or_else(|| {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|delta| delta.as_secs() as i64)
                .unwrap_or(0)
        });
    Ok((metadata.len(), mtime_secs))
}
