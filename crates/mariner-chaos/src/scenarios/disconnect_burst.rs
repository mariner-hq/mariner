//! R5-6 — twenty simultaneous client disconnects must cancel every producer.
//!
//! Each direct-transcode response stream owns a [`TranscodeSession`]; dropping
//! the stream is the disconnect path and kills the child. This scenario starts
//! 20 fake transcodes, drops every session at once, and asserts all pids are
//! gone, the process's fd count returns to its baseline, and no extra tasks
//! survive.

use std::sync::Arc;
use std::time::Duration;

use mariner_core::services::TranscodeService;
use mariner_core::FfmpegRunner;

use crate::fake_ffmpeg::{executable, write_script};
use crate::scenarios::mp4_profile;
use crate::util::{count_open_fds, ensure, pid_alive, wait_for_pid_gone, wait_until};
use crate::{ChaosError, ChaosResult};

/// Simultaneous disconnects (the R5 matrix asks for 20).
const DISCONNECTS: usize = 20;

pub async fn run() -> ChaosResult<()> {
    let tmp = tempfile::tempdir()?;
    let input = tmp.path().join("source.bin");
    tokio::fs::write(&input, b"chaos source").await?;
    // `exec` keeps the fake a single process: no grandchild sleep to leave
    // behind, exactly like the one ffmpeg process it stands in for.
    let script = write_script(tmp.path(), "fake-ffmpeg-idle", "exec sleep 300")?;
    let executable = executable(&script);

    let fd_before = count_open_fds()?;
    let tasks_before = tokio::runtime::Handle::current()
        .metrics()
        .num_alive_tasks();

    let mut sessions = Vec::with_capacity(DISCONNECTS);
    let mut pids = Vec::with_capacity(DISCONNECTS);
    for _ in 0..DISCONNECTS {
        let service =
            TranscodeService::new(Arc::new(FfmpegRunner::with_executable(executable.clone())));
        let session = service
            .start_transcode(&input, &mp4_profile(), 0.0, None)
            .await
            .map_err(|error| ChaosError::Contract(format!("start_transcode failed: {error}")))?;
        let pid = session
            .pid()
            .ok_or_else(|| ChaosError::Contract("transcode session has no child pid".into()))?;
        sessions.push(session);
        pids.push(pid);
    }

    ensure(
        pids.iter().all(|pid| pid_alive(*pid)),
        "not all 20 fake producers were running before the disconnect",
    )?;

    // Disconnect all 20 at once: dropping the stream owner is the route's
    // disconnect cleanup path (TranscodeSession::Drop → SIGKILL).
    drop(sessions);

    for pid in &pids {
        wait_for_pid_gone(*pid, Duration::from_secs(5)).await?;
    }
    ensure(
        pids.iter().all(|pid| !pid_alive(*pid)),
        "at least one producer survived the disconnect",
    )?;

    // Tokio's orphan reaper closes the pipes shortly after the child exits.
    wait_until(Duration::from_secs(5), || {
        let count = count_open_fds().unwrap_or(usize::MAX);
        async move { count <= fd_before + 2 }
    })
    .await
    .map_err(|_| {
        ChaosError::Contract(format!(
            "fd count did not return to its baseline ({fd_before}) after 20 disconnects"
        ))
    })?;
    let fd_after = count_open_fds()?;
    ensure(
        fd_after <= fd_before + 2,
        format!("fd leak after 20 disconnects: before={fd_before}, after={fd_after}"),
    )?;

    let tasks_after = tokio::runtime::Handle::current()
        .metrics()
        .num_alive_tasks();
    ensure(
        tasks_after <= tasks_before + 4,
        format!("task leak after 20 disconnects: before={tasks_before}, after={tasks_after}"),
    )?;
    Ok(())
}
