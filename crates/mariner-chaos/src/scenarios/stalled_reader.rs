//! R5-4 — one stalled reader must not affect another reader or the producer.
//!
//! A remux job is streamed through two independent [`GrowingRemux`] handles.
//! One client never polls and is dropped while the producer is still writing;
//! the other client must still receive every byte. The producer is
//! file-backed and bounded (the stream's channel is capacity 8), so a stalled
//! consumer applies backpressure only to its own spawned reader task.

use std::sync::Arc;
use std::time::Duration;

use futures_util::StreamExt;
use mariner_core::ItemId;
use mariner_core::services::remux::{FfmpegRemuxRunner, RemuxService, RemuxTarget};

use crate::fake_ffmpeg::{executable, write_script};
use crate::util::{ensure, source_key, wait_until};
use crate::{ChaosError, ChaosResult};

/// First chunk the fake ffmpeg writes immediately (bytes).
const FIRST_CHUNK: usize = 262_144;
/// Second chunk written after the stalled reader is dropped (bytes).
const SECOND_CHUNK: usize = 1_048_576;
/// Exact final output size.
const EXPECTED: usize = FIRST_CHUNK + SECOND_CHUNK;

pub async fn run() -> ChaosResult<()> {
    let tmp = tempfile::tempdir()?;
    let source = tmp.path().join("source.mkv");
    tokio::fs::write(&source, vec![0u8; 4096]).await?;
    let (size, mtime_secs) = source_key(&source)?;

    // Write the header immediately, pause long enough for the stalled stream
    // to fill its bounded channel, then append the rest.
    let script = write_script(
        tmp.path(),
        "fake-ffmpeg-growing",
        &format!(
            "out=''\n\
             for arg in \"$@\"; do out=\"$arg\"; done\n\
             head -c {FIRST_CHUNK} /dev/zero > \"$out\"\n\
             sleep 0.5\n\
             head -c {SECOND_CHUNK} /dev/zero >> \"$out\"\n\
             sleep 0.5"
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

    let handle = match service
        .ensure_remuxed(&item, &source, size, mtime_secs, 0.0)
        .await
        .map_err(|error| ChaosError::Contract(format!("ensure_remuxed failed: {error}")))?
    {
        RemuxTarget::Growing { handle } => handle,
        RemuxTarget::Complete { .. } => {
            return Err(ChaosError::Contract(
                "a fresh remux target was already complete".into(),
            ));
        }
    };

    // The stalled client: the stream's reader task starts, fills its bounded
    // channel at EOF, and is then abandoned without ever being polled.
    let stalled = handle.clone().into_stream();

    // A second, healthy client consumes concurrently from the same producer.
    let healthy_handle = handle.clone();
    let healthy = tokio::spawn(async move {
        let mut stream = healthy_handle.into_stream();
        let mut received = 0usize;
        while let Some(chunk) = stream.next().await {
            received += chunk.map_err(ChaosError::Io)?.len();
        }
        Ok::<usize, ChaosError>(received)
    });

    // Give the producer time to fill the stalled client's channel, then drop
    // it (the disconnect) while the healthy reader is still live.
    tokio::time::sleep(Duration::from_millis(300)).await;
    drop(stalled);

    let received = healthy.await??;
    ensure(
        received == EXPECTED,
        format!("healthy reader received {received} bytes, expected {EXPECTED}"),
    )?;
    wait_until(Duration::from_secs(5), || {
        let service = service.clone();
        let target = target.clone();
        async move { service.is_complete(&target).await }
    })
    .await
    .map_err(|_| ChaosError::Contract("remux did not complete after the healthy read".into()))?;

    let on_disk = tokio::fs::metadata(&target).await?.len();
    ensure(
        on_disk == EXPECTED as u64,
        format!("producer wrote {on_disk} bytes, expected {EXPECTED}"),
    )?;
    ensure(
        !service.is_failed(&target).await,
        "the stalled reader turned the producer into a failed job",
    )?;
    Ok(())
}
