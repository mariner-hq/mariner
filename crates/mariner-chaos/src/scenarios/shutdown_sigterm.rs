//! R5-1 — graceful shutdown reaps a live media child.
//!
//! Starts a direct-transcode session whose fake ffmpeg ignores everything but
//! a real `SIGTERM`, then runs the production [`ShutdownCoordinator`]. The
//! contract: the coordinator's registered watcher stops the child through the
//! bounded `SIGTERM` → `SIGKILL` path, the child is reaped inside the grace,
//! and no fake ffmpeg survives.

use std::sync::Arc;
use std::time::{Duration, Instant};

use mariner_core::services::TranscodeService;
use mariner_core::shutdown::ShutdownCoordinator;
use mariner_core::FfmpegRunner;

use crate::fake_ffmpeg::{executable, shell_quote, write_script};
use crate::scenarios::mp4_profile;
use crate::util::{ensure, pid_alive, wait_for_path, wait_for_pid_gone};
use crate::{ChaosError, ChaosResult};

pub async fn run() -> ChaosResult<()> {
    let tmp = tempfile::tempdir()?;
    let input = tmp.path().join("source.bin");
    tokio::fs::write(&input, b"chaos source").await?;

    let term_marker = tmp.path().join("sigterm.marker");
    let ready_marker = tmp.path().join("ready.marker");
    let script = write_script(
        tmp.path(),
        "fake-ffmpeg-sigterm",
        &format!(
            "term_marker={term}\n\
             ready_marker={ready}\n\
             trap 'echo term > \"$term_marker\"; exit 0' TERM\n\
             echo ready > \"$ready_marker\"\n\
             printf 'chaos'\n\
             while :; do sleep 0.05; done",
            term = shell_quote(&term_marker),
            ready = shell_quote(&ready_marker),
        ),
    )?;

    let coordinator = ShutdownCoordinator::new();
    let runner = FfmpegRunner::with_executable(executable(&script));
    let service = TranscodeService::new(Arc::new(runner)).with_shutdown(coordinator.clone());

    let session = service
        .start_transcode(&input, &mp4_profile(), 0.0, None)
        .await
        .map_err(|error| ChaosError::Contract(format!("start_transcode failed: {error}")))?;
    let pid = session
        .pid()
        .ok_or_else(|| ChaosError::Contract("transcode session has no child pid".into()))?;
    ensure(pid_alive(pid), format!("fake ffmpeg {pid} is not running"))?;
    wait_for_path(&ready_marker, Duration::from_secs(2)).await?;

    let grace = Duration::from_secs(3);
    let started = Instant::now();
    let report = coordinator.shutdown(grace).await;
    let elapsed = started.elapsed();

    ensure(
        report.finished == 1,
        format!("expected one finished media task, got {report:?}"),
    )?;
    ensure(
        report.aborted == 0 && report.abandoned == 0,
        format!("shutdown had to abort/abandon the media task: {report:?}"),
    )?;
    ensure(
        elapsed < grace,
        format!(
            "shutdown took {} ms, longer than the {grace:?} grace",
            elapsed.as_millis()
        ),
    )?;
    ensure(
        tokio::fs::try_exists(&term_marker).await?,
        "fake ffmpeg did not observe SIGTERM (the graceful path was skipped)",
    )?;
    wait_for_pid_gone(pid, Duration::from_secs(2)).await?;
    ensure(
        !pid_alive(pid),
        format!("fake ffmpeg {pid} survived shutdown"),
    )?;

    drop(session);
    Ok(())
}
