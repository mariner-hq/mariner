//! Direct HTTP body lifetime. Reserve one queue entry exclusively for a
//! terminal error so even an entirely unpolled body cannot block cleanup.
use super::{Progress, TranscodeByteStream, TranscodeLease, TranscodeServiceError, take_cause};
use mariner_media::process::{DEFAULT_STOP_POLICY, STDERR_SETTLE_TIMEOUT};
use mariner_media::transcode::TranscodeError;
use std::io;
use std::sync::atomic::Ordering;
use std::time::Duration;
use tokio::io::AsyncReadExt;
use tokio::process::ChildStdout;
use tokio::sync::mpsc;
use tokio::time::Instant;

const DATA_SLOTS: usize = 8;
type Sender = mpsc::Sender<io::Result<Vec<u8>>>;

#[derive(Debug)]
enum Stop {
    Disconnected,
    ConsumerStall(Duration),
    ProducerStall,
    Shutdown,
    Failed,
}

impl TranscodeLease {
    pub(super) fn start_pump(
        mut self,
        mut stdout: ChildStdout,
        mut buf: Vec<u8>,
        first: Vec<u8>,
    ) -> Result<TranscodeByteStream, TranscodeServiceError> {
        let (tx, rx) = mpsc::channel(DATA_SLOTS + 1);
        let coordinator = self.shutdown.take();
        let shutdown = coordinator.as_ref().map(|c| c.token()).unwrap_or_default();
        let pump = async move {
            let Ok(terminal) = tx.reserve().await else {
                return;
            };
            let result = tokio::select! {
                biased;
                _ = shutdown.cancelled() => Err(Stop::Shutdown),
                _ = tx.closed() => Err(Stop::Disconnected),
                _ = self.watchdog.cancel.cancelled() => Err(Stop::ProducerStall),
                result = self.copy(&tx, &mut stdout, &mut buf, first) => result,
            };
            let message = match result {
                Ok(()) => return,
                Err(Stop::Disconnected) => {
                    tracing::debug!(reason = "disconnect", "direct transcode reader left");
                    return;
                }
                Err(Stop::ConsumerStall(elapsed)) => {
                    self.watchdog.cancel.cancel();
                    let outcome = self.session.control().stop(DEFAULT_STOP_POLICY).await;
                    tracing::warn!(
                        reason = "consumer_stall",
                        blocked_ms = elapsed.as_millis(),
                        ?outcome,
                        "direct transcode reader stopped draining"
                    );
                    "transcode reader stalled"
                }
                Err(Stop::Shutdown) => {
                    // The lease watcher also handles shutdown before first byte.
                    // stop() takes the child at most once; both tasks are tracked.
                    let outcome = self.session.control().stop(DEFAULT_STOP_POLICY).await;
                    tracing::debug!(
                        reason = "shutdown",
                        ?outcome,
                        "direct transcode pump stopped"
                    );
                    "transcode stopped"
                }
                Err(Stop::ProducerStall) => "transcode stalled",
                Err(Stop::Failed) => "transcode failed",
            };
            terminal.send(Err(io::Error::other(message)));
        };
        if let Some(coordinator) = coordinator {
            coordinator.spawn("direct-transcode-pump", pump);
            if coordinator.is_shutting_down() {
                return Err(TranscodeError::Cancelled.into());
            }
        } else {
            tokio::spawn(pump);
        }
        Ok(TranscodeByteStream { rx })
    }

    async fn copy(
        &self,
        tx: &Sender,
        stdout: &mut ChildStdout,
        buf: &mut [u8],
        first: Vec<u8>,
    ) -> Result<(), Stop> {
        send(tx, first, &self.progress, self.stall_timeout).await?;
        loop {
            let n = stdout.read(buf).await.map_err(|error| {
                tracing::warn!(%error, "direct transcode stdout read failed");
                Stop::Failed
            })?;
            if n == 0 {
                break;
            }
            self.progress.bytes.fetch_add(n as u64, Ordering::Relaxed);
            send(tx, buf[..n].to_vec(), &self.progress, self.stall_timeout).await?;
        }
        let status = self.session.wait_exit().await;
        if take_cause(&self.cause).is_some() {
            // stop() interrupts wait_exit before reaping. Keep the watchdog
            // and its permit alive until the bounded stop actually finishes.
            self.watchdog.cancel.cancelled().await;
            return Err(Stop::ProducerStall);
        }
        match status {
            Some(Ok(s)) if s.success() => Ok(()),
            other => {
                let stderr = self.stderr.tail_settled(STDERR_SETTLE_TIMEOUT).await;
                tracing::warn!(status = ?other, stderr = %stderr.trim(), "direct transcode failed");
                Err(Stop::Failed)
            }
        }
    }
}

async fn send(
    tx: &Sender,
    chunk: Vec<u8>,
    progress: &Progress,
    limit: Duration,
) -> Result<(), Stop> {
    let slot = match tx.try_reserve() {
        Ok(slot) => slot,
        Err(mpsc::error::TrySendError::Closed(_)) => return Err(Stop::Disconnected),
        Err(mpsc::error::TrySendError::Full(_)) => {
            // Only a full queue starts the clock. Each poll frees a slot and
            // gives the next blocked chunk a fresh deadline.
            progress.blocked.store(true, Ordering::Release);
            let since = Instant::now();
            let result = tokio::time::timeout(limit, tx.reserve()).await;
            progress.blocked.store(false, Ordering::Release);
            result
                .map_err(|_| Stop::ConsumerStall(since.elapsed()))?
                .map_err(|_| Stop::Disconnected)?
        }
    };
    slot.send(Ok(chunk));
    Ok(())
}

#[cfg(test)]
mod tests;
