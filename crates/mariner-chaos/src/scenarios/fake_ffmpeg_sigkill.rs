//! R5-2 — a media child that dies without a graceful exit is tombstoned.
//!
//! The fake ffmpeg records its pid and `kill -9`s itself. The remux service
//! must observe a failed run, remove the partial output, write the `.failed`
//! tombstone (so the decision layer falls back to transcode instead of
//! respawning a doomed job), clear its in-flight entry, and leave no orphan.

use std::sync::Arc;
use std::time::Duration;

use mariner_core::ItemId;
use mariner_core::services::remux::{FfmpegRemuxRunner, RemuxService, RemuxTarget};

use crate::fake_ffmpeg::{executable, shell_quote, write_script};
use crate::util::{ensure, pid_alive, read_pid, source_key, wait_for_path, wait_for_pid_gone};
use crate::{ChaosError, ChaosResult};

pub async fn run() -> ChaosResult<()> {
    let tmp = tempfile::tempdir()?;
    let source = tmp.path().join("source.mkv");
    tokio::fs::write(&source, vec![0u8; 4096]).await?;
    let (size, mtime_secs) = source_key(&source)?;

    let pid_file = tmp.path().join("ffmpeg.pid");
    let script = write_script(
        tmp.path(),
        "fake-ffmpeg-sigkill",
        &format!(
            "pid_file={pid}\necho $$ > \"$pid_file\"\nkill -9 $$",
            pid = shell_quote(&pid_file),
        ),
    )?;

    let service = RemuxService::with_runner(
        Arc::new(FfmpegRemuxRunner::with_executable(executable(&script))),
        tmp.path().join("cache"),
        2,
        3600,
    );
    let item = ItemId::new();
    let target = service.remux_path(&item, size, mtime_secs, 0.0);

    match service
        .ensure_remuxed(&item, &source, size, mtime_secs, 0.0)
        .await
        .map_err(|error| ChaosError::Contract(format!("ensure_remuxed failed: {error}")))?
    {
        RemuxTarget::Growing { .. } => {}
        RemuxTarget::Complete { .. } => {
            return Err(ChaosError::Contract(
                "a fresh remux target was already complete".into(),
            ));
        }
    }

    wait_for_path(&pid_file, Duration::from_secs(2)).await?;
    let pid = read_pid(&pid_file)?;
    let failed_marker = RemuxService::failed_marker_for(&target);
    wait_for_path(&failed_marker, Duration::from_secs(5)).await?;

    ensure(
        !tokio::fs::try_exists(&target).await?,
        "a failed remux left its partial output on disk",
    )?;
    ensure(
        service.is_failed(&target).await,
        "the failed remux did not leave a .failed tombstone",
    )?;
    ensure(
        service.in_flight_snapshots().await.is_empty(),
        "the failed remux stayed in the in-flight registry",
    )?;

    wait_for_pid_gone(pid, Duration::from_secs(2)).await?;
    ensure(
        !pid_alive(pid),
        format!("fake ffmpeg {pid} was left as an orphan"),
    )?;
    Ok(())
}
