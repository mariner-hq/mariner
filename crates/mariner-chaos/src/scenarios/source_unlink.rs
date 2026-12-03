//! The source vanishes while a session is running.
//!
//! The fake ffmpeg watches its input path, so removing the source makes the child
//! exit non-zero. The remux service must fail the job cleanly: partial removed,
//! `.failed` tombstone written, in-flight entry cleared, and no crash. HLS covers
//! the same observable contract through its `SourceIdentity` fingerprint check.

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
        "fake-ffmpeg-source-gone",
        &format!(
            "out=''\n\
             for arg in \"$@\"; do out=\"$arg\"; done\n\
             pid_file={pid}\n\
             source={source}\n\
             echo $$ > \"$pid_file\"\n\
             head -c 4096 /dev/zero > \"$out\"\n\
             while [ -e \"$source\" ]; do sleep 0.05; done\n\
             exit 1",
            pid = shell_quote(&pid_file),
            source = shell_quote(&source),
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
    ensure(
        tokio::fs::try_exists(&source).await?,
        "source disappeared before the injected fault",
    )?;

    // The fault: unlink the live source.
    tokio::fs::remove_file(&source).await?;

    let failed_marker = RemuxService::failed_marker_for(&target);
    wait_for_path(&failed_marker, Duration::from_secs(5)).await?;
    ensure(
        !tokio::fs::try_exists(&target).await?,
        "the failed job left its partial output on disk",
    )?;
    ensure(
        service.in_flight_snapshots().await.is_empty(),
        "the failed job stayed in the in-flight registry",
    )?;
    wait_for_pid_gone(pid, Duration::from_secs(2)).await?;
    ensure(
        !pid_alive(pid),
        format!("fake ffmpeg {pid} survived the source unlink"),
    )?;
    Ok(())
}
