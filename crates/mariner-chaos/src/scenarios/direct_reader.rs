//! A non-reading HTTP body must not retain the only direct encoder slot.
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures_util::{Stream, StreamExt};
use mariner_core::FfmpegRunner;
use mariner_core::services::TranscodeService;
use mariner_core::shutdown::ShutdownCoordinator;

use super::mp4_profile;
use crate::fake_ffmpeg::{executable, write_script};
use crate::util::{ensure, wait_for_pid_gone, wait_until};
use crate::{ChaosError, ChaosResult};

const STALL: Duration = Duration::from_secs(1);
// SIGTERM grace + kill grace + scheduler allowance, in addition to the stall.
const STOP: Duration = Duration::from_millis(3500);

#[derive(Debug, Copy, Clone)]
enum Reader {
    Stalled,
    Disconnected,
    Shutdown,
    Slow,
}

pub async fn run() -> ChaosResult<()> {
    for reader in [
        Reader::Stalled,
        Reader::Disconnected,
        Reader::Shutdown,
        Reader::Slow,
    ] {
        let bound = match reader {
            Reader::Stalled => STALL + STOP,
            Reader::Slow => Duration::from_secs(30),
            _ => STOP,
        };
        tokio::time::timeout(bound + STOP, exercise(reader, bound))
            .await
            .map_err(|_| ChaosError::Contract(format!("{reader:?} scenario timed out")))??;
    }
    Ok(())
}

async fn exercise(reader: Reader, bound: Duration) -> ChaosResult<()> {
    let tmp = tempfile::tempdir()?;
    let source = tmp.path().join("source");
    tokio::fs::write(&source, b"fixture").await?;
    let script = write_script(
        tmp.path(),
        "direct",
        "exec dd if=/dev/zero bs=65536 count=32",
    )?;
    let runner = FfmpegRunner::with_executable(executable(&script));
    let coordinator = ShutdownCoordinator::new();
    // Both handles share the semaphore. Only the probe may request new work
    // after shutdown, when the normal handle refuses it before acquisition.
    // A missing disconnect/shutdown handler must fail before either watchdog
    // could rescue it.
    let stall = match reader {
        Reader::Disconnected | Reader::Shutdown => Duration::from_secs(30),
        Reader::Stalled | Reader::Slow => STALL,
    };
    let probe =
        TranscodeService::new(Arc::new(runner)).with_streaming_limits(1, bound, STOP, stall);
    let service = probe.clone().with_shutdown(coordinator.clone());
    let profile = mp4_profile();
    let lease = service
        .start_transcode(&source, &profile, 0., None)
        .await
        .map_err(|e| ChaosError::Contract(e.to_string()))?;
    let pid = lease
        .pid()
        .ok_or_else(|| ChaosError::Contract("missing fake pid".into()))?;
    let stream = lease
        .start_stream()
        .await
        .map_err(|e| ChaosError::Contract(e.to_string()))?;
    // Observe all eight data chunks without polling the body. The source
    // exceeds the queue and pipe combined, so the producer cannot finish.
    wait_until(STOP, || async { stream.size_hint().0 == 8 }).await?;
    let mut body = Some(stream);
    let started = Instant::now();
    let drive = async {
        match reader {
            Reader::Stalled => {}
            Reader::Disconnected => drop(body.take()),
            Reader::Shutdown => {
                let report = coordinator.shutdown(STOP).await;
                ensure(
                    report.aborted == 0 && report.abandoned == 0,
                    format!("{report:?}"),
                )?;
            }
            Reader::Slow => {
                let mut bytes = 0;
                if let Some(stream) = body.as_mut() {
                    while let Some(chunk) = stream.next().await {
                        bytes += chunk?.len();
                        tokio::time::sleep(Duration::from_millis(40)).await;
                    }
                }
                ensure(
                    bytes == 2 * 1024 * 1024 && started.elapsed() > STALL,
                    "slow stream truncated or too fast",
                )?;
            }
        }
        ChaosResult::Ok(())
    };
    let reap = async {
        wait_for_pid_gone(pid, bound).await?;
        ChaosResult::Ok(started.elapsed())
    };
    let acquire = async {
        let next = probe
            .start_transcode(&source, &profile, 0., None)
            .await
            .map_err(|e| {
                ChaosError::Contract(format!("{reader:?} did not release capacity: {e}"))
            })?;
        let elapsed = started.elapsed();
        let next_pid = next
            .pid()
            .ok_or_else(|| ChaosError::Contract("missing follow-up pid".into()))?;
        drop(next);
        wait_for_pid_gone(next_pid, STOP).await?;
        ChaosResult::Ok(elapsed)
    };
    let ((), reaped, acquired) = tokio::try_join!(drive, reap, acquire)?;
    eprintln!("{reader:?}: child gone {reaped:?}, following request acquired {acquired:?}");
    ensure(
        reaped <= bound && acquired <= bound,
        format!("{reader:?} exceeded {bound:?}"),
    )?;
    drop(body);
    Ok(())
}
