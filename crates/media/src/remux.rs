//! Remux subprocess runner (mkv -> fragmented MP4, `-c copy`).
//!
//! The ffmpeg half of the remux path; core's `RemuxService` owns caching,
//! concurrency, and cancellation.

use std::path::Path;

use async_trait::async_trait;
use thiserror::Error;
use tokio_util::sync::CancellationToken;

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
}

/// Default [`RemuxRunner`]: resolves ffmpeg from `PATH`.
#[derive(Debug, Clone, Default)]
pub struct FfmpegRemuxRunner {
    executable: String,
}

impl FfmpegRemuxRunner {
    pub fn new() -> Self {
        Self {
            executable: TRANSCODER.to_owned(),
        }
    }

    /// Use a specific executable (a custom path or a stub binary in tests).
    pub fn with_executable(executable: impl Into<String>) -> Self {
        Self {
            executable: executable.into(),
        }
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
            // First video + first audio only: the capability decision is made on
            // the primary streams, and a secondary stream the MP4 muxer cannot
            // carry would fail the whole remux. `?` makes the audio map optional
            // for video-only sources. Subtitles are dropped deliberately — the
            // player loads those from the ORIGINAL file via the subtitle API.
            .arg("-map")
            .arg("0:v:0")
            .arg("-map")
            .arg("0:a:0?")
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

        // Drain stderr concurrently (capped): `wait_with_output` would do this
        // implicitly, but the run races cancellation, so the child must not
        // deadlock on a full stderr pipe while we wait.
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| RemuxRunError::SpawnError("failed to take remux stderr".into()))?;
        let stderr_task = tokio::spawn(async move {
            let mut buf = Vec::with_capacity(4096);
            let mut capped = tokio::io::AsyncReadExt::take(stderr, 64 * 1024);
            tokio::io::AsyncReadExt::read_to_end(&mut capped, &mut buf)
                .await
                .unwrap_or_default();
            buf
        });

        let status = tokio::select! {
            res = child.wait() => res.map_err(|e| RemuxRunError::SpawnError(e.to_string()))?,
            _ = cancel.cancelled() => {
                // Shutdown / re-anchor: SIGTERM first so ffmpeg closes the partial
                // MP4, then a bounded SIGKILL and reap. The stderr drain is still
                // awaited so the runner never leaves a task behind.
                let stopped =
                    crate::process::stop_child(&mut child, crate::process::DEFAULT_STOP_POLICY)
                        .await;
                let _ = stderr_task.await;
                if !stopped.is_reaped() {
                    tracing::warn!(
                        outcome = ?stopped,
                        "remux child could not be reaped during cancellation"
                    );
                }
                return Err(RemuxRunError::Cancelled);
            }
        };

        let stderr = stderr_task.await.unwrap_or_default();

        if !status.success() {
            return Err(RemuxRunError::RemuxFailed {
                status: status.to_string(),
                stderr: String::from_utf8_lossy(&stderr).trim().to_owned(),
            });
        }
        Ok(())
    }
}
