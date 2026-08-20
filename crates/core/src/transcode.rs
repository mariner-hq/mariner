//! Software transcoding via external subprocess.
//!
//! Spawns a transcoding tool as an external process, pipes its stdout back
//! as a byte stream, and handles process lifecycle (kill on disconnect via
//! [`TranscodeSession::Drop`], no orphaned processes).
//!
//! # Host dependency
//!
//! The default runner resolves the transcoding tool from `PATH`. The
//! executable path is injectable via the [`TranscodeRunner`] trait so tests
//! can substitute a stub.
//!
//! # Command safety
//!
//! The runner uses `tokio::process::Command` with explicit argument vectors —
//! no shell, no string interpolation, the input path is passed as a single
//! argument. Same command-construction rule as [`crate::probe`].
//!
//! # Runtime safety
//!
//! `tokio::process::Command` is async, so it never blocks executor threads
//! when called from async contexts.

use std::path::Path;

use async_trait::async_trait;
use thiserror::Error;

/// The default transcoder binary name resolved from `PATH`.
pub const TRANSCODER: &str = "ffmpeg";

/// The ffmpeg input argument for `input`: ffmpeg has no end-of-options
/// marker, so a relative path starting with `-` would be parsed as an option
/// (a library path like `-media/movies` is legal today). Anchor such paths
/// with `./`; absolute paths are already unambiguous. Mirrors the HLS
/// command's `input_arg`.
fn anchored_input(input: &Path) -> String {
    let s = input.to_string_lossy();
    if !input.is_absolute() && s.starts_with('-') {
        format!("./{s}")
    } else {
        s.into_owned()
    }
}

// ---------------------------------------------------------------------------
// Transcode runner abstraction
// ---------------------------------------------------------------------------

/// Runs a transcode subprocess for one input file.
///
/// Abstracted so the transcode service can be tested without a real
/// transcoder on `PATH` — the same injection style as metadata providers
/// and [`crate::probe::ProbeRunner`]. The default implementation is
/// [`FfmpegRunner`].
#[async_trait]
pub trait TranscodeRunner: Send + Sync {
    /// Spawn a transcode for `input` targeting `profile`.
    ///
    /// `profile` carries the target container and codec names — the
    /// caller (service) has already validated they are supported.
    async fn run(
        &self,
        input: &Path,
        video_encoder: &str,
        audio_encoder: &str,
        container_format: &str,
        extra_flags: &[&str],
    ) -> Result<TranscodeSession, TranscodeError>;
}

/// Default [`TranscodeRunner`]: resolves ffmpeg from `PATH`.
#[derive(Debug, Clone, Default)]
pub struct FfmpegRunner {
    executable: String,
}

impl FfmpegRunner {
    /// Create a runner that uses the default `ffmpeg` binary from `PATH`.
    pub fn new() -> Self {
        Self {
            executable: TRANSCODER.to_owned(),
        }
    }

    /// Create a runner that uses a specific executable (for testing with a
    /// custom path or stub binary).
    pub fn with_executable(executable: impl Into<String>) -> Self {
        Self {
            executable: executable.into(),
        }
    }
}

#[async_trait]
impl TranscodeRunner for FfmpegRunner {
    async fn run(
        &self,
        input: &Path,
        video_encoder: &str,
        audio_encoder: &str,
        container_format: &str,
        extra_flags: &[&str],
    ) -> Result<TranscodeSession, TranscodeError> {
        let mut cmd = tokio::process::Command::new(&self.executable);
        cmd.arg("-hide_banner")
            .arg("-loglevel")
            .arg("error")
            .arg("-i")
            // Anchor a relative dash-prefixed path so it can't be parsed as
            // an ffmpeg option (same hardening as the HLS command).
            .arg(anchored_input(input));

        if !video_encoder.is_empty() {
            cmd.arg("-c:v").arg(video_encoder);
        }
        if !audio_encoder.is_empty() {
            cmd.arg("-c:a").arg(audio_encoder);
        }

        cmd.arg("-f").arg(container_format);

        for flag in extra_flags {
            cmd.arg(flag);
        }

        cmd.arg("pipe:1")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);

        // FUTURE: spawn a task to drain stderr into a buffer so error
        // messages are preserved when the child exits before we read them.

        let child = cmd.spawn().map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => {
                TranscodeError::TranscoderNotFound(self.executable.clone())
            }
            _ => TranscodeError::SpawnError(e.to_string()),
        })?;

        Ok(TranscodeSession { child })
    }
}

/// Hardware-accelerated transcoding via NVIDIA NVENC.
///
/// Structurally identical to [`FfmpegRunner`] — both spawn the same
/// `ffmpeg` binary with the same command construction. The only
/// difference is the video encoder name (`h264_nvenc` vs `libx264`),
/// which is passed in by the caller. The separate struct exists for
/// testability (a `RecordingTranscodeRunner` pattern needs two distinct
/// runner slots to verify which path was taken).
#[derive(Debug, Clone, Default)]
pub struct NvencRunner;

#[async_trait]
impl TranscodeRunner for NvencRunner {
    async fn run(
        &self,
        input: &Path,
        video_encoder: &str,
        audio_encoder: &str,
        container_format: &str,
        extra_flags: &[&str],
    ) -> Result<TranscodeSession, TranscodeError> {
        let mut cmd = tokio::process::Command::new(TRANSCODER);
        cmd.arg("-hide_banner")
            .arg("-loglevel")
            .arg("error")
            .arg("-i")
            .arg(anchored_input(input));

        if !video_encoder.is_empty() {
            cmd.arg("-c:v").arg(video_encoder);
        }
        if !audio_encoder.is_empty() {
            cmd.arg("-c:a").arg(audio_encoder);
        }

        cmd.arg("-f").arg(container_format);

        for flag in extra_flags {
            cmd.arg(flag);
        }

        cmd.arg("pipe:1")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);

        let child = cmd.spawn().map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => {
                TranscodeError::TranscoderNotFound(TRANSCODER.to_owned())
            }
            _ => TranscodeError::SpawnError(e.to_string()),
        })?;

        Ok(TranscodeSession { child })
    }
}

// ---------------------------------------------------------------------------
// Transcode session
// ---------------------------------------------------------------------------

/// A running transcode process streaming output.
///
/// The child process is killed when the session is dropped — this is how
/// client-disconnect cleanup works. The handler wraps both the session and
/// its stdout so the session lives as long as the stream is being read.
///
/// # Lifetime contract
///
/// Call [`take_stdout`](Self::take_stdout) to get the stdout stream, then
/// hold the session alive while reading from it. Dropping the session kills
/// the child.
///
/// Do NOT call `into_stdout(self)` — that would consume the session and
/// kill ffmpeg before any bytes are streamed.
pub struct TranscodeSession {
    pub(crate) child: tokio::process::Child,
}

impl std::fmt::Debug for TranscodeSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TranscodeSession")
            .field("child_id", &self.child.id())
            .finish()
    }
}

impl TranscodeSession {
    /// Take stdout without consuming the session.
    ///
    /// The session must be kept alive while the returned stdout is read —
    /// dropping the session kills the child process.
    pub fn take_stdout(&mut self) -> Result<tokio::process::ChildStdout, TranscodeError> {
        // stdout is piped at spawn time (Stdio::piped()), so this only fails
        // if stdout was already taken — a caller bug, surfaced as an error
        // rather than a panic (ADR-006).
        self.child.stdout.take().ok_or_else(|| {
            TranscodeError::SpawnError("stdout already taken from transcode session".into())
        })
    }
}

impl Drop for TranscodeSession {
    fn drop(&mut self) {
        let _ = self.child.start_kill();
    }
}

// ---------------------------------------------------------------------------
// Error type
// ---------------------------------------------------------------------------

/// Errors that can occur when spawning or running a transcode subprocess.
#[derive(Error, Debug, Clone, PartialEq, Eq)]
pub enum TranscodeError {
    /// The transcoder executable was not found on `PATH`.
    #[error("transcoder not found: {0}")]
    TranscoderNotFound(String),

    /// The transcoder failed at runtime (bad input, missing codec, …).
    #[error("transcode failed (exit {status}): {stderr}")]
    TranscodeFailed {
        /// Exit status description, e.g. "exit status: 1".
        status: String,
        /// Stderr output (may be empty in v1 — see module-level FUTURE note).
        stderr: String,
    },

    /// The transcoder could not be spawned (I/O error unrelated to PATH).
    #[error("failed to spawn transcoder: {0}")]
    SpawnError(String),
}

// ---------------------------------------------------------------------------
// Stub runner (test-only)
// ---------------------------------------------------------------------------

/// A [`TranscodeRunner`] that replays canned output via a real subprocess.
///
/// Uses `cat` to echo the input file as "transcoded" output — sufficient
/// for pipeline integration tests without depending on a real ffmpeg.
///
/// Gated behind `test-utils` so production builds never compile it.
#[cfg(any(test, feature = "test-utils"))]
#[derive(Debug, Clone, Default)]
pub struct StubTranscodeRunner;

#[cfg(any(test, feature = "test-utils"))]
#[async_trait]
impl TranscodeRunner for StubTranscodeRunner {
    async fn run(
        &self,
        input: &Path,
        _video_encoder: &str,
        _audio_encoder: &str,
        _container_format: &str,
        _extra_flags: &[&str],
    ) -> Result<TranscodeSession, TranscodeError> {
        let child = tokio::process::Command::new("cat")
            .arg(input)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| match e.kind() {
                std::io::ErrorKind::NotFound => {
                    TranscodeError::TranscoderNotFound("cat".to_owned())
                }
                _ => TranscodeError::SpawnError(e.to_string()),
            })?;

        Ok(TranscodeSession { child })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anchored_input_prefixes_only_relative_dash_paths() {
        assert_eq!(
            anchored_input(Path::new("/media/movies/in.mkv")),
            "/media/movies/in.mkv"
        );
        assert_eq!(anchored_input(Path::new("movies/in.mkv")), "movies/in.mkv");
        // A relative path starting with `-` would be parsed as an ffmpeg
        // option — the `./` anchor is exactly the hardening this helper adds.
        assert_eq!(
            anchored_input(Path::new("-media/movies/in.mkv")),
            "./-media/movies/in.mkv"
        );
    }
}
