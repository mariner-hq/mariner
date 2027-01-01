//! Remux subprocess runner (mkv -> fragmented MP4, `-c copy`).
//!
//! The ffmpeg half of the remux path; core's `RemuxService` owns caching,
//! concurrency, and cancellation.

use std::path::Path;
use std::time::{Duration, Instant, UNIX_EPOCH};

use async_trait::async_trait;
use thiserror::Error;
use tokio_util::sync::CancellationToken;

use crate::process::{STDERR_SETTLE_TIMEOUT, StallTracker, StderrHandle};
use crate::transcode::{TRANSCODER, anchored_input};

/// Errors from a single remux subprocess run.
#[derive(Error, Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum RemuxRunError {
    /// The transcoder executable was not found on `PATH`.
    #[error("transcoder not found: {0}")]
    TranscoderNotFound(String),

    /// The remux failed at runtime (bad input, unmuxable stream, …).
    #[error("remux failed (exit {status}): {stderr}")]
    RemuxFailed {
        /// Exit status description, e.g. "exit status: 1".
        status: String,
        /// Captured stderr — the actionable diagnostic at `-loglevel error`.
        stderr: String,
    },

    /// The subprocess could not be spawned (I/O error unrelated to PATH).
    #[error("failed to spawn remux: {0}")]
    SpawnError(String),

    /// The job was cancelled (a re-anchor replaced it, or shutdown) — not a remux
    /// failure; the partial output is removed either way.
    #[error("remux cancelled")]
    Cancelled,

    /// No output and no child CPU progress for the stall timeout: the child
    /// was stopped and reaped.
    #[error("remux stalled (no output or CPU progress): {stderr}")]
    Stalled {
        /// Captured bounded stderr tail, for server-side diagnostics.
        stderr: String,
    },
}

// --- Runner abstraction ---

/// Runs one remux subprocess: `ffmpeg -ss <anchor>? -c copy <input> → <output>`.
///
/// Abstracted so the service is testable without ffmpeg on `PATH`.
#[async_trait]
pub trait RemuxRunner: Send + Sync {
    /// Remux `input` into `output` (a fragmented MP4), anchored at
    /// `start_seconds` by a fast input seek. The seek is keyframe-aligned and the
    /// mp4 muxer rebases timestamps to ~0, so media time 0 = content
    /// `start_seconds`. On error the output must be absent or incomplete; when
    /// `cancel` fires the child is killed and [`RemuxRunError::Cancelled`] returned.
    async fn remux(
        &self,
        input: &Path,
        output: &Path,
        start_seconds: f64,
        cancel: CancellationToken,
    ) -> Result<(), RemuxRunError>;

    async fn remux_audio(
        &self,
        input: &Path,
        output: &Path,
        start_seconds: f64,
        audio_index: Option<i64>,
        cancel: CancellationToken,
    ) -> Result<(), RemuxRunError> {
        if audio_index.is_some() {
            return Err(RemuxRunError::SpawnError(
                "runner cannot select audio".into(),
            ));
        }
        self.remux(input, output, start_seconds, cancel).await
    }
}

/// Default [`RemuxRunner`]: resolves ffmpeg from `PATH`.
#[derive(Debug, Clone)]
pub struct FfmpegRemuxRunner {
    executable: String,
    stall_timeout: Duration,
}

impl Default for FfmpegRemuxRunner {
    fn default() -> Self {
        Self::new()
    }
}

impl FfmpegRemuxRunner {
    pub fn new() -> Self {
        Self {
            executable: TRANSCODER.to_owned(),
            stall_timeout: Duration::from_secs(300),
        }
    }

    /// Use a specific executable (a custom path or a stub binary in tests).
    pub fn with_executable(executable: impl Into<String>) -> Self {
        Self {
            executable: executable.into(),
            stall_timeout: Duration::from_secs(300),
        }
    }

    /// How long the runner tolerates flat output-file and CPU progress before
    /// stopping the child as stalled.
    pub fn with_stall_timeout(mut self, timeout: Duration) -> Self {
        self.stall_timeout = timeout;
        self
    }
}

/// Cheap progress signature of the output file the remuxer writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct FileProgress {
    len: u64,
    mtime_ns: u128,
}

async fn file_progress(path: &Path) -> FileProgress {
    match tokio::fs::metadata(path).await {
        Ok(meta) => FileProgress {
            len: meta.len(),
            mtime_ns: meta
                .modified()
                .ok()
                .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                .map(|duration| duration.as_nanos())
                .unwrap_or(0),
        },
        Err(_) => FileProgress::default(),
    }
}

#[async_trait]
impl RemuxRunner for FfmpegRemuxRunner {
    async fn remux(
        &self,
        input: &Path,
        output: &Path,
        start_seconds: f64,
        cancel: CancellationToken,
    ) -> Result<(), RemuxRunError> {
        self.remux_audio(input, output, start_seconds, None, cancel)
            .await
    }

    async fn remux_audio(
        &self,
        input: &Path,
        output: &Path,
        start_seconds: f64,
        audio_index: Option<i64>,
        cancel: CancellationToken,
    ) -> Result<(), RemuxRunError> {
        let mut cmd = tokio::process::Command::new(&self.executable);
        cmd.arg("-hide_banner")
            .arg("-nostdin")
            .arg("-y")
            .arg("-loglevel")
            .arg("error");
        // Fast input seek to the playhead (resume / far seek). Keyframe
        // granularity is fine — GOPs are a few seconds and the mp4 muxer rebases
        // timestamps to ~0, so media 0 = content `start_seconds`, exactly like HLS.
        if start_seconds > 0.0 {
            cmd.arg("-ss").arg(format!("{start_seconds:.3}"));
        }
        cmd.arg("-i")
            // Anchor a relative dash-prefixed path so ffmpeg cannot parse it as an
            // option (same hardening as the transcode command).
            .arg(anchored_input(input))
            // An explicit choice must exist. `?` makes the default map optional
            // for video-only sources. Subtitles are dropped deliberately — the
            // player loads those from the ORIGINAL file via the subtitle API.
            .arg("-map")
            .arg("0:v:0")
            .arg("-map")
            .arg(audio_index.map_or_else(|| "0:a:0?".to_owned(), |i| format!("0:{i}")))
            // Stream copy, no re-encode. The flags make the file playable while it
            // is still growing (empty_moov at the front) and align fragment
            // boundaries with keyframes.
            .arg("-c")
            .arg("copy")
            .arg("-movflags")
            .arg("+frag_keyframe+empty_moov+default_base_moof")
            .arg("-f")
            .arg("mp4")
            .arg(output)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);

        let mut child = cmd.spawn().map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => {
                RemuxRunError::TranscoderNotFound(self.executable.clone())
            }
            _ => RemuxRunError::SpawnError(e.to_string()),
        })?;

        // Drain stderr continuously through the shared bounded tail so a chatty
        // child cannot block and the failure diagnostics survive cancellation.
        let stderr = child
            .stderr
            .take()
            .map(StderrHandle::spawn)
            .unwrap_or_default();

        // Two-signal stall watchdog: both output-file progress and child CPU
        // ticks must stay flat for the full timeout before the child is reaped.
        let pid = child.id();
        let mut tracker = StallTracker::<FileProgress>::new(self.stall_timeout);
        let mut stall_tick = tokio::time::interval(StallTracker::<FileProgress>::poll_interval(
            self.stall_timeout,
        ));
        stall_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

        let status = loop {
            tokio::select! {
                res = child.wait() => {
                    break res.map_err(|e| RemuxRunError::SpawnError(e.to_string()))?;
                }
                _ = cancel.cancelled() => {
                    // Shutdown / re-anchor: SIGTERM first so ffmpeg closes the partial
                    // MP4, then a bounded SIGKILL and reap.
                    let stopped =
                        crate::process::stop_child(&mut child, crate::process::DEFAULT_STOP_POLICY)
                            .await;
                    let _ = stderr.tail_settled(STDERR_SETTLE_TIMEOUT).await;
                    if !stopped.is_reaped() {
                        tracing::warn!(
                            outcome = ?stopped,
                            "remux child could not be reaped during cancellation"
                        );
                    }
                    return Err(RemuxRunError::Cancelled);
                }
                _ = stall_tick.tick() => {
                    let Some(pid) = pid else {
                        continue;
                    };
                    let cpu = crate::process::child_cpu_ticks(pid).await;
                    let progress = file_progress(output).await;
                    if tracker.observe(Instant::now(), progress, cpu) {
                        let stopped =
                            crate::process::stop_child(&mut child, crate::process::DEFAULT_STOP_POLICY)
                                .await;
                        let stderr = stderr.tail_settled(STDERR_SETTLE_TIMEOUT).await;
                        if !stopped.is_reaped() {
                            tracing::warn!(
                                outcome = ?stopped,
                                "stalled remux child could not be reaped"
                            );
                        }
                        tracing::warn!(
                            timeout_s = self.stall_timeout.as_secs(),
                            stderr = %stderr,
                            "remux producer stalled (no output or CPU progress); stopped"
                        );
                        return Err(RemuxRunError::Stalled {
                            stderr: stderr.trim().to_owned(),
                        });
                    }
                }
            }
        };

        let stderr = stderr.tail_settled(STDERR_SETTLE_TIMEOUT).await;

        if !status.success() {
            return Err(RemuxRunError::RemuxFailed {
                status: status.to_string(),
                stderr: stderr.trim().to_owned(),
            });
        }
        Ok(())
    }
}
