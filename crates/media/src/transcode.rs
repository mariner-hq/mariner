//! Software transcoding via external subprocess.
//!
//! Spawns the transcoder with explicit argument vectors (no shell) and streams
//! its stdout back as bytes. The session owns the child and kills it on drop, so
//! a client disconnect never orphans ffmpeg. `tokio::process` keeps the spawns
//! off executor threads, and the executable path is injectable for tests.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use async_trait::async_trait;
use thiserror::Error;

use crate::process::{STDERR_SETTLE_TIMEOUT, StderrHandle};

pub const TRANSCODER: &str = "ffmpeg";

/// The ffmpeg input argument for `input`. ffmpeg has no end-of-options marker, so
/// a relative path starting with `-` would be parsed as an option; anchor such
/// paths with `./`. Absolute paths are already unambiguous.
pub fn anchored_input(input: &Path) -> String {
    let s = input.to_string_lossy();
    if !input.is_absolute() && s.starts_with('-') {
        format!("./{s}")
    } else {
        s.into_owned()
    }
}

/// Escape a filesystem path for an ffmpeg filtergraph option value (the
/// `subtitles=` burn-in filter). The parser splits on `,`, `:`, `[`, `]`, `;` and
/// escapes with `\`. Spaces need none — the argument is a single argv element.
fn escape_filter_path(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let mut out = String::with_capacity(raw.len());
    for c in raw.chars() {
        if matches!(c, '\\' | '\'' | ':' | ',' | '[' | ']' | ';' | '=') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

// --- Transcode runner abstraction ----------------------------------------------

/// Runs a transcode subprocess for one input file.
///
/// Abstracted so the service can be tested without a real transcoder on `PATH`.
#[async_trait]
#[allow(clippy::too_many_arguments)]
pub trait TranscodeRunner: Send + Sync {
    /// Spawn a transcode for `input` targeting `profile`.
    ///
    /// `pre_input_flags` go BEFORE `-i` (device init) — VAAPI needs `-vaapi_device`
    /// up front so `hwupload` has a device; per-mechanism `extra_flags` ride the
    /// output section. `start_seconds` > 0 fast-seeks so a resumed session starts
    /// at the playhead.
    async fn run(
        &self,
        input: &Path,
        pre_input_flags: &[&str],
        video_encoder: &str,
        audio_encoder: &str,
        container_format: &str,
        extra_flags: &[&str],
        start_seconds: f64,
    ) -> Result<TranscodeSession, TranscodeError>;
}

/// Default [`TranscodeRunner`]: resolves ffmpeg from `PATH`.
#[derive(Debug, Clone, Default)]
pub struct FfmpegRunner {
    executable: String,
}

impl FfmpegRunner {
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
#[allow(clippy::too_many_arguments)]
impl TranscodeRunner for FfmpegRunner {
    async fn run(
        &self,
        input: &Path,
        pre_input_flags: &[&str],
        video_encoder: &str,
        audio_encoder: &str,
        container_format: &str,
        extra_flags: &[&str],
        start_seconds: f64,
    ) -> Result<TranscodeSession, TranscodeError> {
        let mut cmd = tokio::process::Command::new(&self.executable);
        cmd.arg("-hide_banner")
            .arg("-loglevel")
            .arg("error")
            // Device-init flags (e.g. VAAPI `-vaapi_device`) must precede `-i`.
            .args(pre_input_flags);
        // An anchored request fast-seeks the input so the fallback honors the
        // playhead instead of restarting from 0.
        if start_seconds > 0.0 {
            cmd.arg("-ss").arg(format!("{start_seconds:.3}"));
        }
        cmd.arg("-i")
            // Anchor a relative dash-prefixed path so ffmpeg cannot parse it as
            // an option (same hardening as the HLS command).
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
                TranscodeError::TranscoderNotFound(self.executable.clone())
            }
            _ => TranscodeError::SpawnError(e.to_string()),
        })?;

        Ok(TranscodeSession::from_child(child))
    }
}

// --- Transcode session ---------------------------------------------------------

/// Shared ownership of one direct-transcode child.
///
/// The response stream owns the [`TranscodeSession`], but the shutdown
/// coordinator, stall watchdog, and startup path may also need to stop or wait on
/// the same child. The async child slot keeps the child owned by the control
/// while a waiter observes it; `stop` cancels an in-flight `wait_exit` so the
/// stopper can take, signal, and reap the child without waiting on a leaked
/// handle.
pub struct TranscodeControl {
    child: tokio::sync::Mutex<Option<tokio::process::Child>>,
    stdout: std::sync::Mutex<Option<tokio::process::ChildStdout>>,
    /// Wakes `wait_exit` when a stopper is about to take the child, so it
    /// releases the slot instead of awaiting a child it no longer owns.
    stop_signal: tokio_util::sync::CancellationToken,
    /// OS pid while the child is alive; zero after it is taken/reaped.
    pid: AtomicU32,
    /// The bounded stderr tail, drained from spawn so a chatty child can never
    /// fill its pipe and failure diagnostics survive.
    stderr: StderrHandle,
    /// Fires when the session ends, so the shutdown watcher stops waiting after
    /// a normal playback instead of lingering for the whole process lifetime.
    released: tokio::sync::Notify,
}

impl TranscodeControl {
    fn new(mut child: tokio::process::Child) -> Self {
        let pid = child.id().unwrap_or(0);
        let stdout = child.stdout.take();
        let stderr = child
            .stderr
            .take()
            .map(StderrHandle::spawn)
            .unwrap_or_default();
        Self {
            child: tokio::sync::Mutex::new(Some(child)),
            stdout: std::sync::Mutex::new(stdout),
            stop_signal: tokio_util::sync::CancellationToken::new(),
            pid: AtomicU32::new(pid),
            stderr,
            released: tokio::sync::Notify::new(),
        }
    }

    /// The bounded stderr tail captured for this child.
    pub fn stderr(&self) -> StderrHandle {
        self.stderr.clone()
    }

    fn clear_pid(&self) {
        self.pid.store(0, Ordering::Relaxed);
    }

    /// The transcode child's OS pid, while it is still runnable.
    pub fn pid(&self) -> Option<u32> {
        let pid = self.pid.load(Ordering::Relaxed);
        (pid != 0).then_some(pid)
    }

    /// Take stdout without consuming the session.
    pub fn take_stdout(&self) -> Result<tokio::process::ChildStdout, TranscodeError> {
        // stdout is piped at spawn time, so this only fails if it was already
        // taken — a caller bug, surfaced as an error rather than a panic.
        self.stdout
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take()
            .ok_or_else(|| {
                TranscodeError::SpawnError("stdout already taken from transcode session".into())
            })
    }

    /// Stop the child on the shutdown/stall path: cancel any in-flight
    /// `wait_exit`, then SIGTERM, bounded grace, SIGKILL, bounded reap. `None`
    /// when another stopper or the natural-exit path already took the child.
    pub async fn stop(
        &self,
        policy: crate::process::StopPolicy,
    ) -> Option<crate::process::ChildStop> {
        self.stop_signal.cancel();
        let mut child = self.take_child().await?;
        Some(crate::process::stop_child(&mut child, policy).await)
    }

    async fn take_child(&self) -> Option<tokio::process::Child> {
        let mut guard = self.child.lock().await;
        let child = guard.take();
        if child.is_some() {
            self.clear_pid();
        }
        child
    }

    /// Wait for the child's natural exit and reap it. A concurrent `stop`
    /// cancels this wait and takes the child, yielding `None`; the child is
    /// never detached from the shared slot while it is still running.
    pub async fn wait_exit(&self) -> Option<std::io::Result<std::process::ExitStatus>> {
        let mut guard = self.child.lock().await;
        let outcome = {
            let child = guard.as_mut()?;
            tokio::select! {
                biased;
                _ = self.stop_signal.cancelled() => None,
                status = child.wait() => Some(status),
            }
        };
        if outcome.is_some() {
            guard.take();
            self.clear_pid();
        }
        outcome
    }

    fn release(&self) {
        self.released.notify_one();
    }

    /// Resolves when the session is dropped (or stopped).
    pub async fn released(&self) {
        self.released.notified().await;
    }
}

impl std::fmt::Debug for TranscodeControl {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TranscodeControl")
            .field("child_id", &self.pid())
            .finish()
    }
}

/// A running transcode process streaming output.
///
/// The child is killed when the session is dropped — that is how a client
/// disconnect cleans up. Take the stdout stream with
/// [`take_stdout`](Self::take_stdout) and keep the session alive while reading it;
/// consuming the session would kill ffmpeg before any bytes are streamed.
pub struct TranscodeSession {
    control: std::sync::Arc<TranscodeControl>,
}

impl std::fmt::Debug for TranscodeSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TranscodeSession")
            .field("child_id", &self.control.pid())
            .finish()
    }
}

impl TranscodeSession {
    /// Wrap a spawned child in a session (the runner boundary).
    pub fn from_child(child: tokio::process::Child) -> Self {
        Self {
            control: std::sync::Arc::new(TranscodeControl::new(child)),
        }
    }

    /// The shared control (the shutdown watcher's half of the child).
    pub fn control(&self) -> std::sync::Arc<TranscodeControl> {
        self.control.clone()
    }

    /// The transcode child's OS pid, while it runs.
    pub fn pid(&self) -> Option<u32> {
        self.control.pid()
    }

    /// Take stdout without consuming the session. The session must outlive the
    /// returned stream — dropping it kills the child.
    pub fn take_stdout(&mut self) -> Result<tokio::process::ChildStdout, TranscodeError> {
        self.control.take_stdout()
    }

    /// The bounded stderr tail captured for this child.
    pub fn stderr(&self) -> StderrHandle {
        self.control.stderr()
    }

    /// The stderr tail once the drain reaches EOF, bounded by `timeout`.
    pub async fn stderr_tail_settled(&self, timeout: std::time::Duration) -> String {
        self.control.stderr().tail_settled(timeout).await
    }

    /// Wait for the child's natural exit and reap it. `None` when a stopper
    /// already took the child.
    pub async fn wait_exit(&self) -> Option<std::io::Result<std::process::ExitStatus>> {
        self.control.wait_exit().await
    }
}

impl Drop for TranscodeSession {
    fn drop(&mut self) {
        self.control.stop_signal.cancel();
        match self.control.child.try_lock() {
            Ok(mut guard) => {
                if let Some(mut child) = guard.take() {
                    self.control.clear_pid();
                    // A naturally-finished child is a zombie until someone waits on it,
                    // so reap it here rather than leaving it to tokio's orphan reaper.
                    // A still-running child gets the immediate kill — the client
                    // disconnected and there is no output to flush.
                    let _ = child.try_wait();
                    let _ = child.start_kill();
                }
            }
            Err(_) => {
                // A wait_exit was holding the slot while awaiting the child; its
                // cancellation above wakes it, then the follow-up task takes the
                // child and kills it. If there is no runtime left, kill_on_drop on
                // the child is the final backstop.
                if let Ok(handle) = tokio::runtime::Handle::try_current() {
                    let control = self.control.clone();
                    handle.spawn(async move {
                        if let Some(mut child) = control.take_child().await {
                            let _ = child.try_wait();
                            let _ = child.start_kill();
                        }
                    });
                }
            }
        }
        self.control.release();
    }
}

// --- Error type ----------------------------------------------------------------

/// Errors that can occur when spawning or running a transcode subprocess.
#[derive(Error, Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum TranscodeError {
    /// The transcoder executable was not found on `PATH`.
    #[error("transcoder not found: {0}")]
    TranscoderNotFound(String),

    /// The transcoder run failed (bad input, missing codec, …).
    #[error("transcode failed (exit {status}): {stderr}")]
    TranscodeFailed {
        /// Exit status description, e.g. "exit status: 1".
        status: String,
        stderr: String,
    },

    /// The transcoder could not be spawned (I/O error unrelated to PATH).
    #[error("failed to spawn transcoder: {0}")]
    SpawnError(String),

    /// The run was cancelled (shutdown or a job cancel): the child was stopped with
    /// a bounded `SIGTERM`→`SIGKILL` and the partial output removed — not a
    /// transcode failure.
    #[error("transcode cancelled")]
    Cancelled,

    /// No output and no child CPU progress for the stall timeout (or no first
    /// output before the startup deadline): the child was stopped and reaped.
    #[error("transcode stalled: {stderr}")]
    Stalled {
        /// Captured bounded stderr tail, for server-side diagnostics.
        stderr: String,
    },
}

// --- Stub runner (test-only) ---------------------------------------------------

/// A [`TranscodeRunner`] that replays canned output via a real subprocess.
///
/// Uses `cat` to echo the input as "transcoded" output, which is enough for
/// pipeline integration tests without a real ffmpeg. Gated behind `test-utils`.
#[cfg(any(test, feature = "test-utils"))]
#[derive(Debug, Clone, Default)]
pub struct StubTranscodeRunner;

#[cfg(any(test, feature = "test-utils"))]
#[async_trait]
#[allow(clippy::too_many_arguments)]
impl TranscodeRunner for StubTranscodeRunner {
    async fn run(
        &self,
        input: &Path,
        _pre_input_flags: &[&str],
        _video_encoder: &str,
        _audio_encoder: &str,
        _container_format: &str,
        _extra_flags: &[&str],
        _start_seconds: f64,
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

        Ok(TranscodeSession::from_child(child))
    }
}

// --- Encoder / container mappings (ffmpeg name mapping). -----------------------

/// Map a profile video codec name to the ffmpeg encoder name.
pub fn video_encoder_for(codec: &str) -> Option<&'static str> {
    match codec.to_lowercase().as_str() {
        "h264" => Some("libx264"),
        "h265" | "hevc" => Some("libx265"),
        "vp9" => Some("libvpx-vp9"),
        "vp8" => Some("libvpx"),
        "av1" => Some("libaom-av1"),
        _ => None,
    }
}

/// Map a profile audio codec name to the ffmpeg encoder name.
pub fn audio_encoder_for(codec: &str) -> Option<&'static str> {
    match codec.to_lowercase().as_str() {
        "aac" => Some("aac"),
        "mp3" => Some("libmp3lame"),
        "opus" => Some("libopus"),
        "vorbis" => Some("libvorbis"),
        "flac" => Some("flac"),
        _ => None,
    }
}

/// Map a profile container name to ffmpeg's `-f` value + extra flags.
pub fn container_args(container: &str) -> Option<(&'static str, &'static [&'static str])> {
    match container.to_lowercase().as_str() {
        // Same MP4 mux flags as the remux path (`+` set-semantics +
        // default_base_moof), so downloads and Direct Stream write the same
        // fragmented-MP4 shape.
        "mp4" => Some((
            "mp4",
            &["-movflags", "+frag_keyframe+empty_moov+default_base_moof"],
        )),
        "webm" => Some(("webm", &[])),
        "mkv" => Some(("matroska", &[])),
        "ogg" => Some(("ogg", &[])),
        _ => None,
    }
}

/// Containers the remux path (`-c copy` → fMP4) can convert from: their streams
/// are structurally compatible with MP4, so a stream copy is legal. ffprobe
/// reports comma-joined aliases (e.g. `matroska,webm`), so each token is matched.
pub const REMUXABLE_SOURCE_CONTAINERS: &[&str] = &["matroska", "webm", "avi", "mov", "flv"];

/// Video codecs the remux path can carry into an MP4 and browsers can play.
/// `-c copy` cannot convert, so the source codec must already be one of these.
pub const REMUXABLE_VIDEO_CODECS: &[&str] = &["h264", "hevc", "av1", "vp9"];

/// Whether the (video, audio) pair can ride in a browser-playable MP4. Video-only
/// sources are allowed — the muxer handles the missing audio stream.
pub fn remuxable_pair(video: &str, audio: Option<&str>) -> bool {
    match audio {
        Some(a) => {
            (video.eq_ignore_ascii_case("h264")
                && (a.eq_ignore_ascii_case("aac") || a.eq_ignore_ascii_case("mp3")))
                || (video.eq_ignore_ascii_case("hevc") && a.eq_ignore_ascii_case("aac"))
                || ((video.eq_ignore_ascii_case("av1") || video.eq_ignore_ascii_case("vp9"))
                    && a.eq_ignore_ascii_case("opus"))
        }
        None => true, // video-only source
    }
}

// --- TranscodeService ----------------------------------------------------------

/// Build the extra ffmpeg flags from container flags + stream exclusion.
///
/// `-vn`/`-an` skip the stream the profile does not want, so video cannot leak
/// into an audio-only profile or vice versa. AAC is capped at 6 channels because
/// ADTS cannot carry more than 7 channel configurations, so an 8-channel source
/// would otherwise fail the whole session.
pub fn build_extra_flags<'a>(
    base_flags: &[&'a str],
    video_enc: &str,
    audio_enc: &str,
    audio_channels: Option<i64>,
) -> Vec<&'a str> {
    let mut flags: Vec<&str> = base_flags.to_vec();
    if video_enc.is_empty() && !audio_enc.is_empty() {
        flags.push("-vn");
    }
    if audio_enc.is_empty() && !video_enc.is_empty() {
        flags.push("-an");
    }
    if audio_enc == "aac" && audio_channels.is_some_and(|ch| ch > 6) {
        flags.extend(["-ac", "6"]);
    }
    if video_enc == "libaom-av1" {
        // libaom's default preset is extremely slow; the direct-transcode
        // software AV1 path is a fallback, so favour speed over compression.
        flags.extend(["-cpu-used", "8", "-row-mt", "1"]);
    }
    flags
}

// --- Offline download rendition (H.264/AAC fMP4) -------------------------------

/// Download rendition audio bitrate (AAC).
const DOWNLOAD_AUDIO_BITRATE: &str = "128k";

/// The video encoder for one prepared copy — hardware when the caller resolved one.
/// Slices keep the spec copyable and allocation-free.
#[derive(Debug, Clone, Copy)]
pub struct DownloadVideoEncoder<'a> {
    /// The ffmpeg encoder name (`libx264`, `h264_vaapi`, `hevc_nvenc`, …).
    pub name: &'a str,
    /// Flags that must appear before `-i` (VAAPI's `-vaapi_device`).
    pub input_flags: &'a [String],
    /// Encoder options emitted after `-c:v <name>` (NVENC's `-gpu`).
    pub flags: &'a [String],
    /// Filter-graph suffix (VAAPI's `,format=nv12,hwupload`).
    pub filter_suffix: &'a str,
    /// Hardware encoders ignore the software thread cap.
    pub hardware: bool,
}

/// One prepared-copy rendition: the ladder rung plus the codecs/container the user
/// chose. Validation (what this build can encode, what the source supports) is the
/// caller's job.
#[derive(Debug, Clone, Copy)]
pub struct DownloadTranscodeSpec<'a> {
    pub width: u32,
    pub height: u32,
    pub video_bitrate_kbps: u32,
    pub container: &'a str,
    /// The output codec: `h264`, `hevc` or `av1`.
    pub video_codec: &'a str,
    /// `aac`; any other value falls back to AAC.
    pub audio_codec: &'a str,
    pub encoder: DownloadVideoEncoder<'a>,
    /// HDR/color plan for this output.
    pub color: &'a crate::color::ColorPlan,
}

/// A subtitle burn-in applied to one prepared copy.
///
/// Text tracks render through libass after scaling; embedded bitmap streams
/// (PGS/DVD) composite directly on the source-resolution CPU frames before the
/// scale/pad chain so the overlay aligns with the source even when the copy is
/// downscaled. Surface-fed hardware encoders still upload the CPU frames through
/// their normal filter suffix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DownloadBurnIn {
    /// A standalone text subtitle file rendered with ffmpeg's `subtitles=`.
    Text(PathBuf),
    /// An embedded bitmap subtitle stream, identified by its absolute ffmpeg
    /// input stream index (`0:<index>`).
    EmbeddedBitmap { stream_index: i64 },
}

/// One progress tick parsed from `-progress pipe:1`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TranscodeProgress {
    /// Media time processed, in microseconds.
    pub out_time_us: i64,
    /// Encoder throughput in multiples of realtime, when reported.
    pub speed: Option<f64>,
}

/// Parse one `-progress` line's media timestamp (microseconds). `out_time_us` is
/// authoritative; the older `out_time_ms` field is also in **microseconds** despite
/// its name, so it is accepted as the same unit. Unrelated keys return `None`.
pub fn parse_out_time_us(line: &str) -> Option<i64> {
    let (key, value) = line.trim().split_once('=')?;
    match key {
        "out_time_us" | "out_time_ms" => value.trim().parse::<i64>().ok(),
        _ => None,
    }
}

/// Parse one `-progress` line's encoder throughput (`2.5x` → `2.5`).
pub fn parse_speed(line: &str) -> Option<f64> {
    let (key, value) = line.trim().split_once('=')?;
    if key != "speed" {
        return None;
    }
    value.trim().trim_end_matches('x').parse::<f64>().ok()
}

/// Whether this build can encode `codec` (probes `ffmpeg -h encoder=<name>`).
pub async fn encoder_available(codec: &str) -> bool {
    let Some(encoder) = video_encoder_for(codec) else {
        return false;
    };
    tokio::process::Command::new(TRANSCODER)
        .args(["-hide_banner", "-h", &format!("encoder={encoder}")])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .await
        .map(|status| status.success())
        .unwrap_or(false)
}

/// Build the full ffmpeg argument vector for one prepared copy, separate from the
/// spawn so the hardware/software command shape is unit-testable without a GPU.
fn download_ffmpeg_args(
    spec: &DownloadTranscodeSpec<'_>,
    input: &Path,
    output: &Path,
    burn_in: Option<&DownloadBurnIn>,
    threads: u32,
) -> Result<Vec<String>, TranscodeError> {
    fn push(args: &mut Vec<String>, value: &str) {
        args.push(value.to_owned());
    }

    let audio_enc = audio_encoder_for(spec.audio_codec).unwrap_or("aac");
    let (container_fmt, base_flags) = container_args(spec.container).ok_or_else(|| {
        TranscodeError::SpawnError(format!("no container for {}", spec.container))
    })?;

    let tone_map = spec
        .color
        .tone_map_filter()
        .map(|filter| format!("{filter},"))
        .unwrap_or_default();
    let base_filter = format!(
        "{tone_map}scale={}:{}:force_original_aspect_ratio=decrease,pad={}:{}:(ow-iw)/2:(oh-ih)/2,format={}",
        spec.width,
        spec.height,
        spec.width,
        spec.height,
        spec.color.output_pix_fmt()
    );
    let mut filter = base_filter.clone();
    let mut filter_complex: Option<String> = None;
    match burn_in {
        Some(DownloadBurnIn::EmbeddedBitmap { stream_index }) => {
            // Overlay on source-resolution CPU frames before scaling/padding,
            // then feed the resolved encoder (which may upload to hardware).
            let graph = format!(
                "[0:v][0:{stream_index}]overlay=eof_action=pass:repeatlast=0,{base_filter}{}",
                spec.encoder.filter_suffix
            );
            filter_complex = Some(format!("{graph}[vout]"));
        }
        Some(DownloadBurnIn::Text(subtitle)) => {
            filter.push_str(&format!(",subtitles={}", escape_filter_path(subtitle)));
            // Surface-fed encoders (VAAPI) upload the frames into the device
            // after the CPU-side scale/pad/burn-in chain.
            filter.push_str(spec.encoder.filter_suffix);
        }
        None => {
            // Surface-fed encoders (VAAPI) upload the frames into the device
            // after the CPU-side scale/pad chain.
            filter.push_str(spec.encoder.filter_suffix);
        }
    }

    let mut args: Vec<String> = Vec::new();
    push(&mut args, "-hide_banner");
    push(&mut args, "-loglevel");
    push(&mut args, "error");
    push(&mut args, "-nostats");
    push(&mut args, "-progress");
    push(&mut args, "pipe:1");
    // Device-init flags (VAAPI) must precede the input.
    args.extend(spec.encoder.input_flags.iter().cloned());
    push(&mut args, "-i");
    push(&mut args, &anchored_input(input));
    let uses_complex = filter_complex.is_some();
    if let Some(graph) = filter_complex {
        push(&mut args, "-filter_complex");
        push(&mut args, &graph);
        push(&mut args, "-map");
        push(&mut args, "[vout]");
        // Keep the source audio when present; optional map lets a silent source
        // through without failing the copy.
        push(&mut args, "-map");
        push(&mut args, "0:a:0?");
    }
    push(&mut args, "-c:v");
    push(&mut args, spec.encoder.name);
    if spec.encoder.name == "libaom-av1" {
        // libaom's default preset is far too slow for an interactive download;
        // this path is a fallback, so favour speed over compression.
        push(&mut args, "-cpu-used");
        push(&mut args, "8");
        push(&mut args, "-row-mt");
        push(&mut args, "1");
    }
    push(&mut args, "-b:v");
    args.push(format!("{}k", spec.video_bitrate_kbps));
    // Per-encoder options (NVENC's `-gpu`).
    args.extend(spec.encoder.flags.iter().cloned());
    if !spec.encoder.hardware && threads > 0 {
        push(&mut args, "-threads");
        args.push(threads.to_string());
        push(&mut args, "-filter_threads");
        args.push(threads.to_string());
    }
    push(&mut args, "-c:a");
    push(&mut args, audio_enc);
    push(&mut args, "-b:a");
    push(&mut args, DOWNLOAD_AUDIO_BITRATE);
    if !uses_complex {
        push(&mut args, "-vf");
        push(&mut args, &filter);
    }
    // Apple players only recognize HEVC in MP4 with the hvc1 tag.
    if spec.container.eq_ignore_ascii_case("mp4") && spec.video_codec.eq_ignore_ascii_case("hevc") {
        push(&mut args, "-tag:v");
        push(&mut args, "hvc1");
    }
    for (flag, value) in spec.color.color_tags() {
        push(&mut args, flag);
        push(&mut args, &value);
    }
    push(&mut args, "-f");
    push(&mut args, container_fmt);
    for flag in base_flags {
        push(&mut args, flag);
    }
    push(&mut args, "-y");
    push(&mut args, &output.to_string_lossy());
    Ok(args)
}

/// Transcode `input` into a prepared copy at `output`, returning its size.
///
/// Progress ticks (media microseconds, encoder speed) go to `on_progress`;
/// `threads` caps video/filter parallelism so a download never starves playback.
/// The caller writes to a temporary path and renames on success.
#[allow(clippy::too_many_arguments)]
pub async fn transcode_download_rendition<F>(
    input: &Path,
    output: &Path,
    spec: &DownloadTranscodeSpec<'_>,
    burn_in: Option<&DownloadBurnIn>,
    threads: u32,
    cancel: &tokio_util::sync::CancellationToken,
    mut on_progress: F,
) -> Result<i64, TranscodeError>
where
    F: FnMut(TranscodeProgress) + Send,
{
    let args = download_ffmpeg_args(spec, input, output, burn_in, threads)?;
    let mut cmd = tokio::process::Command::new(TRANSCODER);
    cmd.args(&args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);

    let mut child = cmd.spawn().map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => TranscodeError::TranscoderNotFound(TRANSCODER.to_owned()),
        _ => TranscodeError::SpawnError(e.to_string()),
    })?;

    let Some(stdout) = child.stdout.take() else {
        return Err(TranscodeError::SpawnError("no progress pipe".to_owned()));
    };
    let stderr = child
        .stderr
        .take()
        .map(StderrHandle::spawn)
        .unwrap_or_default();

    let mut lines = tokio::io::AsyncBufReadExt::lines(tokio::io::BufReader::new(stdout));
    let mut out_time_us = 0_i64;
    let mut speed = None;
    let read_progress = async {
        while let Ok(Some(line)) = lines.next_line().await {
            if let Some(parsed) = parse_out_time_us(&line) {
                out_time_us = parsed;
            }
            if let Some(parsed) = parse_speed(&line) {
                speed = Some(parsed);
            }
            if line.trim_start().starts_with("progress=") {
                on_progress(TranscodeProgress {
                    out_time_us,
                    speed: speed.take(),
                });
            }
        }
    };

    // A shutdown or job cancel stops the child *explicitly* — SIGTERM so the MP4
    // closes cleanly, a bounded SIGKILL, then a bounded reap — instead of dropping
    // the handle and leaving it to `kill_on_drop`.
    tokio::select! {
        _ = read_progress => {}
        _ = cancel.cancelled() => {
            let stopped =
                crate::process::stop_child(&mut child, crate::process::DEFAULT_STOP_POLICY).await;
            let _ = stderr.tail_settled(STDERR_SETTLE_TIMEOUT).await;
            let _ = tokio::fs::remove_file(output).await;
            if !stopped.is_reaped() {
                tracing::warn!(
                    outcome = ?stopped,
                    "download transcode child could not be reaped during cancellation"
                );
            }
            return Err(TranscodeError::Cancelled);
        }
    }

    let status = tokio::select! {
        status = child.wait() => status
            .map_err(|e| TranscodeError::SpawnError(format!("ffmpeg wait failed: {e}")))?,
        _ = cancel.cancelled() => {
            let stopped =
                crate::process::stop_child(&mut child, crate::process::DEFAULT_STOP_POLICY).await;
            let _ = stderr.tail_settled(STDERR_SETTLE_TIMEOUT).await;
            let _ = tokio::fs::remove_file(output).await;
            if !stopped.is_reaped() {
                tracing::warn!(
                    outcome = ?stopped,
                    "download transcode child could not be reaped during cancellation"
                );
            }
            return Err(TranscodeError::Cancelled);
        }
    };
    let stderr = stderr.tail_settled(STDERR_SETTLE_TIMEOUT).await;

    if !status.success() {
        let stderr_text = stderr.as_str();
        let _ = tokio::fs::remove_file(output).await;
        let lines: Vec<&str> = stderr_text
            .lines()
            .filter(|line| !line.trim().is_empty())
            .collect();
        let start = lines.len().saturating_sub(15);
        return Err(TranscodeError::TranscodeFailed {
            status: status.to_string(),
            stderr: lines[start..].join(" | "),
        });
    }

    let metadata = tokio::fs::metadata(output)
        .await
        .map_err(|e| TranscodeError::SpawnError(e.to_string()))?;
    Ok(metadata.len() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transcode_error_display_is_stable() {
        assert_eq!(
            TranscodeError::TranscoderNotFound("ffmpeg".into()).to_string(),
            "transcoder not found: ffmpeg"
        );
        assert_eq!(
            TranscodeError::TranscodeFailed {
                status: "exit status: 1".into(),
                stderr: "bad input".into(),
            }
            .to_string(),
            "transcode failed (exit exit status: 1): bad input"
        );
        assert_eq!(
            TranscodeError::SpawnError("io error".into()).to_string(),
            "failed to spawn transcoder: io error"
        );
        assert_eq!(TranscodeError::Cancelled.to_string(), "transcode cancelled");
        assert_eq!(
            TranscodeError::Stalled {
                stderr: "hung".into()
            }
            .to_string(),
            "transcode stalled: hung"
        );
    }

    #[test]
    fn anchor_escapes_and_download_input() {
        // The burn-in filter path must escape every filtergraph metacharacter.
        assert_eq!(escape_filter_path(Path::new("/a/b.srt")), "/a/b.srt");
        assert_eq!(
            escape_filter_path(Path::new("/a:b,c.srt")),
            "/a\\:b\\,c.srt"
        );
        assert_eq!(
            escape_filter_path(Path::new("/a'b[s];d.srt")),
            "/a\\'b\\[s\\]\\;d.srt"
        );
        assert_eq!(escape_filter_path(Path::new("/a\\b.srt")), "/a\\\\b.srt");
    }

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

    // --- Encoder mapping -------------------------------------------------------

    #[test]
    fn encoder_mapping_h264() {
        assert_eq!(video_encoder_for("h264"), Some("libx264"));
    }

    #[test]
    fn encoder_mapping_h265() {
        assert_eq!(video_encoder_for("h265"), Some("libx265"));
        assert_eq!(video_encoder_for("hevc"), Some("libx265"));
    }

    #[test]
    fn encoder_mapping_vp9() {
        assert_eq!(video_encoder_for("vp9"), Some("libvpx-vp9"));
    }

    #[test]
    fn encoder_mapping_unknown_video_codec() {
        assert_eq!(video_encoder_for("prores"), None);
    }

    #[test]
    fn encoder_mapping_aac() {
        assert_eq!(audio_encoder_for("aac"), Some("aac"));
    }

    #[test]
    fn encoder_mapping_mp3() {
        assert_eq!(audio_encoder_for("mp3"), Some("libmp3lame"));
    }

    #[test]
    fn encoder_mapping_opus() {
        assert_eq!(audio_encoder_for("opus"), Some("libopus"));
    }

    #[test]
    fn encoder_mapping_unknown_audio_codec() {
        assert_eq!(audio_encoder_for("dts"), None);
    }

    // --- Container mapping -----------------------------------------------------

    #[test]
    fn progress_parser_reads_microseconds_from_both_keys() {
        // `out_time_ms` is microseconds despite the name (ffmpeg legacy quirk).
        assert_eq!(parse_out_time_us("out_time_us=1500000"), Some(1_500_000));
        assert_eq!(parse_out_time_us("out_time_ms=2000000"), Some(2_000_000));
        assert_eq!(parse_out_time_us("speed=1.25x"), None);
        assert_eq!(parse_out_time_us("progress=end"), None);
        assert_eq!(parse_out_time_us("garbage"), None);
    }

    #[test]
    fn progress_parser_reads_the_realtime_multiplier() {
        assert_eq!(parse_speed("speed=1.25x"), Some(1.25));
        assert_eq!(parse_speed("speed=0.75x"), Some(0.75));
        assert_eq!(parse_speed("speed=N/A"), None);
        assert_eq!(parse_speed("out_time_us=1"), None);
    }

    #[test]
    fn encoder_probe_targets_the_mapped_encoder() {
        // The mapping the probe uses; the subprocess itself is covered by
        // `download_transcode_emits_progress_and_writes_the_file` below.
        assert_eq!(video_encoder_for("h264"), Some("libx264"));
        assert_eq!(video_encoder_for("hevc"), Some("libx265"));
        assert_eq!(video_encoder_for("av1"), Some("libaom-av1"));
        assert_eq!(video_encoder_for("nope"), None);
    }

    #[test]
    fn container_mapping_mp4_has_frag_flags() {
        let (fmt, flags) = container_args("mp4").unwrap();
        assert_eq!(fmt, "mp4");
        assert!(flags.contains(&"-movflags"));
        assert!(flags.contains(&"+frag_keyframe+empty_moov+default_base_moof"));
    }

    #[test]
    fn container_mapping_webm_no_extra_flags() {
        let (fmt, flags) = container_args("webm").unwrap();
        assert_eq!(fmt, "webm");
        assert!(flags.is_empty());
    }

    #[test]
    fn container_mapping_mkv() {
        let (fmt, _) = container_args("mkv").unwrap();
        assert_eq!(fmt, "matroska");
    }

    fn spec<'a>(encoder: DownloadVideoEncoder<'a>) -> DownloadTranscodeSpec<'a> {
        DownloadTranscodeSpec {
            width: 1280,
            height: 720,
            video_bitrate_kbps: 2800,
            container: "mp4",
            video_codec: "h264",
            audio_codec: "aac",
            encoder,
            color: &crate::color::ColorPlan::LegacySdr,
        }
    }

    #[test]
    fn software_download_args_cap_threads_and_use_libx264() {
        let args = download_ffmpeg_args(
            &spec(DownloadVideoEncoder {
                name: "libx264",
                input_flags: &[],
                flags: &[],
                filter_suffix: "",
                hardware: false,
            }),
            Path::new("/media/in.mkv"),
            Path::new("/cache/out.mp4"),
            None,
            2,
        )
        .expect("args");
        assert!(args.windows(2).any(|pair| pair == ["-c:v", "libx264"]));
        assert!(args.windows(2).any(|pair| pair == ["-threads", "2"]));
        assert!(!args.iter().any(|arg| arg == "-vaapi_device"));
    }

    #[test]
    fn vaapi_download_args_init_the_device_and_upload_frames() {
        let encoder = crate::hardware::ladder_encoder_for_mechanism(
            crate::hardware::Mechanism::Vaapi,
            0,
            crate::hardware::OutputCodec::H264,
        )
        .expect("h264_vaapi");
        let args = download_ffmpeg_args(
            &spec(DownloadVideoEncoder {
                name: encoder.name,
                input_flags: &encoder.input_flags,
                flags: &encoder.flags,
                filter_suffix: encoder.filter_suffix(),
                hardware: true,
            }),
            Path::new("/media/in.mkv"),
            Path::new("/cache/out.mp4"),
            None,
            4,
        )
        .expect("args");
        let device = args
            .iter()
            .position(|arg| arg == "-vaapi_device")
            .expect("-vaapi_device");
        let input = args.iter().position(|arg| arg == "-i").expect("-i");
        assert!(device < input, "device init must precede the input");
        assert!(args.windows(2).any(|pair| pair == ["-c:v", "h264_vaapi"]));
        assert!(!args.iter().any(|arg| arg == "-threads"));
        assert!(args.iter().any(|arg| arg.contains("format=nv12,hwupload")));
    }

    #[test]
    fn bitmap_download_args_overlay_before_scale_and_keep_hardware_upload() {
        let encoder = crate::hardware::ladder_encoder_for_mechanism(
            crate::hardware::Mechanism::Vaapi,
            0,
            crate::hardware::OutputCodec::H264,
        )
        .expect("h264_vaapi");
        let burn_in = DownloadBurnIn::EmbeddedBitmap { stream_index: 2 };
        let args = download_ffmpeg_args(
            &spec(DownloadVideoEncoder {
                name: encoder.name,
                input_flags: &encoder.input_flags,
                flags: &encoder.flags,
                filter_suffix: encoder.filter_suffix(),
                hardware: true,
            }),
            Path::new("/media/in.mkv"),
            Path::new("/cache/out.mp4"),
            Some(&burn_in),
            4,
        )
        .expect("args");
        let graph = args
            .windows(2)
            .find(|pair| pair[0] == "-filter_complex")
            .map(|pair| pair[1].as_str())
            .expect("-filter_complex");
        assert!(
            graph.starts_with(
                "[0:v][0:2]overlay=eof_action=pass:repeatlast=0,scale=1280:720:force_original_aspect_ratio=decrease,pad=1280:720:(ow-iw)/2:(oh-ih)/2,format=yuv420p,format=nv12,hwupload[vout]"
            ),
            "bitmap overlay must run before scale/pad then upload to the hardware encoder: {graph}"
        );
        assert!(args.windows(2).any(|pair| pair == ["-map", "[vout]"]));
        assert!(args.windows(2).any(|pair| pair == ["-map", "0:a:0?"]));
        assert!(!args.iter().any(|arg| arg == "-vf"));
        assert!(args.windows(2).any(|pair| pair == ["-c:v", "h264_vaapi"]));
        assert!(!args.iter().any(|arg| arg == "-threads"));
        let device = args
            .iter()
            .position(|arg| arg == "-vaapi_device")
            .expect("-vaapi_device");
        let input = args.iter().position(|arg| arg == "-i").expect("-i");
        assert!(device < input, "device init must precede the input");
    }

    #[test]
    fn text_download_args_keep_subtitles_after_scale() {
        let burn_in = DownloadBurnIn::Text(PathBuf::from("/media/subs/a:b.srt"));
        let args = download_ffmpeg_args(
            &spec(DownloadVideoEncoder {
                name: "libx264",
                input_flags: &[],
                flags: &[],
                filter_suffix: "",
                hardware: false,
            }),
            Path::new("/media/in.mkv"),
            Path::new("/cache/out.mp4"),
            Some(&burn_in),
            2,
        )
        .expect("args");
        let filter = args
            .windows(2)
            .find(|pair| pair[0] == "-vf")
            .map(|pair| pair[1].as_str())
            .expect("-vf");
        assert!(
            filter.contains(
                "pad=1280:720:(ow-iw)/2:(oh-ih)/2,format=yuv420p,subtitles=/media/subs/a\\:b.srt"
            ),
            "text burn-in keeps the libass filter after scale/pad: {filter}"
        );
        assert!(!args.iter().any(|arg| arg == "-filter_complex"));
    }

    #[test]
    fn bitmap_download_args_strip_alpha_for_libx265() {
        let args = download_ffmpeg_args(
            &spec(DownloadVideoEncoder {
                name: "libx265",
                input_flags: &[],
                flags: &[],
                filter_suffix: "",
                hardware: false,
            }),
            Path::new("/media/in.mkv"),
            Path::new("/cache/out.mp4"),
            Some(&DownloadBurnIn::EmbeddedBitmap { stream_index: 2 }),
            2,
        )
        .expect("args");
        let graph = args
            .windows(2)
            .find(|pair| pair[0] == "-filter_complex")
            .map(|pair| pair[1].as_str())
            .expect("-filter_complex");
        assert!(
            graph.starts_with("[0:v][0:2]overlay=eof_action=pass:repeatlast=0,"),
            "overlay must pass video through after the last cue: {graph}"
        );
        assert!(
            graph.ends_with(",format=yuv420p[vout]"),
            "libx265 must receive non-alpha yuv420p frames: {graph}"
        );
    }

    #[tokio::test]
    async fn download_transcode_burns_generated_pgs_bitmap_into_frames() {
        let dir = tempfile::tempdir().expect("tempdir");
        let Some(input) = crate::test_support::generate_pgs_sample_video(dir.path()).await else {
            return;
        };
        let output = dir.path().join("burned.mp4");
        let spec = DownloadTranscodeSpec {
            width: 320,
            height: 240,
            video_bitrate_kbps: 400,
            container: "mp4",
            video_codec: "h264",
            audio_codec: "aac",
            encoder: DownloadVideoEncoder {
                name: "libx264",
                input_flags: &[],
                flags: &[],
                filter_suffix: "",
                hardware: false,
            },
            color: &crate::color::ColorPlan::LegacySdr,
        };
        let burn_in = DownloadBurnIn::EmbeddedBitmap { stream_index: 2 };
        let cancel = tokio_util::sync::CancellationToken::new();
        let size = transcode_download_rendition(
            &input,
            &output,
            &spec,
            Some(&burn_in),
            2,
            &cancel,
            |_| {},
        )
        .await
        .expect("bitmap-burned download transcode");
        assert!(size > 0);

        let frame = crate::test_support::decode_frame_rgb24(&output, 1.0)
            .await
            .expect("decode burned frame");
        // 320x240 RGB24; sample PGS box spans x=80..240, y=180..220.
        let pixel = |x: usize, y: usize| {
            let offset = (y * 320 + x) * 3;
            [frame[offset], frame[offset + 1], frame[offset + 2]]
        };
        let burned = pixel(160, 200);
        assert!(
            burned.iter().all(|channel| *channel > 180),
            "the white PGS box must be burned into the center of the frame, got {burned:?}"
        );
        let background = pixel(10, 10);
        assert!(
            background.iter().all(|channel| *channel < 60),
            "outside the subtitle box the black source must stay black, got {background:?}"
        );

        // Video must continue after the final cue (ends at 2.0 s) through the
        // 5 s fixture; `shortest=1` used to truncate the download at the cue.
        let after = crate::test_support::decode_frame_rgb24(&output, 3.5)
            .await
            .expect("decode frame after the last subtitle cue");
        assert_eq!(after.len(), 320 * 240 * 3);
        let after_box = &after[(200 * 320 + 160) * 3..(200 * 320 + 160) * 3 + 3];
        assert!(
            after_box.iter().all(|channel| *channel < 60),
            "subtitle must not remain burned after its last cue: {after_box:?}"
        );
    }

    #[tokio::test]
    async fn download_transcode_burns_generated_dvd_bitmap_into_frames() {
        let dir = tempfile::tempdir().expect("tempdir");
        let Some(input) = crate::test_support::generate_dvd_sample_video(dir.path()).await else {
            return;
        };
        let output = dir.path().join("burned-dvd.mp4");
        let spec = DownloadTranscodeSpec {
            width: 320,
            height: 240,
            video_bitrate_kbps: 400,
            container: "mp4",
            video_codec: "h264",
            audio_codec: "aac",
            encoder: DownloadVideoEncoder {
                name: "libx264",
                input_flags: &[],
                flags: &[],
                filter_suffix: "",
                hardware: false,
            },
            color: &crate::color::ColorPlan::LegacySdr,
        };
        let burn_in = DownloadBurnIn::EmbeddedBitmap { stream_index: 2 };
        let cancel = tokio_util::sync::CancellationToken::new();
        let size = transcode_download_rendition(
            &input,
            &output,
            &spec,
            Some(&burn_in),
            2,
            &cancel,
            |_| {},
        )
        .await
        .expect("DVD bitmap-burned download transcode");
        assert!(size > 0);

        let frame = crate::test_support::decode_frame_rgb24(&output, 1.0)
            .await
            .expect("decode DVD-burned frame");
        let pixel = |x: usize, y: usize| {
            let offset = (y * 320 + x) * 3;
            [frame[offset], frame[offset + 1], frame[offset + 2]]
        };
        let burned = pixel(160, 200);
        assert!(
            burned.iter().all(|channel| *channel > 180),
            "the DVD subtitle bitmap must be burned into the frame, got {burned:?}"
        );
    }

    #[tokio::test]
    async fn download_transcode_burns_pgs_for_libx265_without_alpha_rejection() {
        if !encoder_available("hevc").await {
            eprintln!("skipping libx265 test: HEVC encoder unavailable");
            return;
        }
        let dir = tempfile::tempdir().expect("tempdir");
        let Some(input) = crate::test_support::generate_pgs_sample_video(dir.path()).await else {
            return;
        };
        let output = dir.path().join("burned-hevc.mp4");
        let spec = DownloadTranscodeSpec {
            width: 320,
            height: 240,
            video_bitrate_kbps: 250,
            container: "mp4",
            video_codec: "hevc",
            audio_codec: "aac",
            encoder: DownloadVideoEncoder {
                name: "libx265",
                input_flags: &[],
                flags: &[],
                filter_suffix: "",
                hardware: false,
            },
            color: &crate::color::ColorPlan::LegacySdr,
        };
        let burn_in = DownloadBurnIn::EmbeddedBitmap { stream_index: 2 };
        let cancel = tokio_util::sync::CancellationToken::new();
        let size = transcode_download_rendition(
            &input,
            &output,
            &spec,
            Some(&burn_in),
            2,
            &cancel,
            |_| {},
        )
        .await
        .expect("libx265 bitmap-burned download transcode");
        assert!(size > 0);
    }

    #[test]
    fn hevc_in_mp4_gets_the_hvc1_tag() {
        let mut hevc = spec(DownloadVideoEncoder {
            name: "libx265",
            input_flags: &[],
            flags: &[],
            filter_suffix: "",
            hardware: false,
        });
        hevc.video_codec = "hevc";
        let args = download_ffmpeg_args(
            &hevc,
            Path::new("/media/in.mkv"),
            Path::new("/cache/out.mp4"),
            None,
            0,
        )
        .expect("args");
        assert!(args.windows(2).any(|pair| pair == ["-tag:v", "hvc1"]));
    }

    /// End-to-end process test: generate a tiny clip, transcode it, and assert the
    /// file lands with progress reported. Skipped where ffmpeg is absent so an
    /// environment gap never becomes a false failure.
    #[tokio::test]
    async fn download_transcode_emits_progress_and_writes_the_file() {
        let available = tokio::process::Command::new(TRANSCODER)
            .arg("-version")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .await
            .map(|status| status.success())
            .unwrap_or(false);
        if !available {
            eprintln!("ffmpeg is not installed; skipping the transcode process test");
            return;
        }

        let dir = tempfile::tempdir().expect("tempdir");
        let input = dir.path().join("input.mp4");
        let output = dir.path().join("output.mp4");
        let generated = tokio::process::Command::new(TRANSCODER)
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc=size=320x240:rate=25",
                "-t",
                "2",
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
                "-y",
            ])
            .arg(&input)
            .status()
            .await
            .expect("generate the fixture");
        assert!(generated.success(), "fixture generation must succeed");

        let spec = DownloadTranscodeSpec {
            width: 320,
            height: 240,
            video_bitrate_kbps: 400,
            container: "mp4",
            video_codec: "h264",
            audio_codec: "aac",
            encoder: DownloadVideoEncoder {
                name: "libx264",
                input_flags: &[],
                flags: &[],
                filter_suffix: "",
                hardware: false,
            },
            color: &crate::color::ColorPlan::LegacySdr,
        };
        let mut ticks = 0_u32;
        let cancel = tokio_util::sync::CancellationToken::new();
        let size =
            transcode_download_rendition(&input, &output, &spec, None, 2, &cancel, |progress| {
                if progress.out_time_us > 0 {
                    ticks += 1;
                }
            })
            .await
            .expect("transcode");

        assert!(size > 0, "the output is non-empty");
        assert_eq!(
            std::fs::metadata(&output).expect("output metadata").len(),
            u64::try_from(size).expect("size fits u64")
        );
        assert!(ticks > 0, "at least one progress tick was reported");
    }

    #[test]
    fn libaom_extra_flags_favour_speed() {
        let flags = build_extra_flags(&[], "libaom-av1", "aac", None);
        assert!(flags.windows(2).any(|pair| pair == ["-cpu-used", "8"]));
        assert!(flags.windows(2).any(|pair| pair == ["-row-mt", "1"]));

        let h264 = build_extra_flags(&[], "libx264", "aac", None);
        assert!(!h264.contains(&"-cpu-used"));
    }

    #[test]
    fn libaom_download_args_use_a_fast_preset() {
        let args = download_ffmpeg_args(
            &spec(DownloadVideoEncoder {
                name: "libaom-av1",
                input_flags: &[],
                flags: &[],
                filter_suffix: "",
                hardware: false,
            }),
            Path::new("/media/in.mkv"),
            Path::new("/cache/out.mp4"),
            None,
            2,
        )
        .expect("args");
        assert!(args.windows(2).any(|pair| pair == ["-c:v", "libaom-av1"]));
        assert!(args.windows(2).any(|pair| pair == ["-cpu-used", "8"]));
        assert!(args.windows(2).any(|pair| pair == ["-row-mt", "1"]));
    }

    fn spawn_fake_transcoder() -> tokio::process::Child {
        tokio::process::Command::new("/bin/sh")
            .arg("-c")
            .arg("trap '' TERM; while :; do sleep 0.05; done")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .expect("spawn fake transcoder")
    }

    #[tokio::test]
    async fn control_stop_sigkills_and_reaps_the_transcode_child() {
        let session = TranscodeSession::from_child(spawn_fake_transcoder());
        let pid = session.pid().expect("child pid");
        // Give the shell time to install its SIGTERM trap before the stop.
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;

        let stopped = session
            .control()
            .stop(crate::process::DEFAULT_STOP_POLICY)
            .await
            .expect("the session owns a child");
        assert!(
            matches!(stopped, crate::process::ChildStop::Killed(_)),
            "a SIGTERM-ignoring child is killed: {stopped:?}"
        );
        // SAFETY: signal 0 probes a pid we spawned; no signal is delivered.
        let rc = unsafe { libc::kill(pid as i32, 0) };
        assert_ne!(rc, 0, "the child must be reaped, not left as a zombie");
    }

    #[tokio::test]
    async fn stop_interrupts_wait_exit_and_reaps_the_child() {
        let session = TranscodeSession::from_child(spawn_fake_transcoder());
        let pid = session.pid().expect("child pid");
        let control = session.control();
        let waiter = tokio::spawn(async move { control.wait_exit().await });
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;

        let stopped = session
            .control()
            .stop(crate::process::DEFAULT_STOP_POLICY)
            .await
            .expect("stop owns the child while wait_exit is pending");
        assert!(
            matches!(stopped, crate::process::ChildStop::Killed(_)),
            "a SIGTERM-ignoring child is killed: {stopped:?}"
        );
        let waited = tokio::time::timeout(std::time::Duration::from_secs(2), waiter)
            .await
            .expect("wait_exit must wake when stop takes the child")
            .expect("wait_exit task");
        assert!(
            waited.is_none(),
            "stop owns the reaped child, so the waiter observes None"
        );
        // SAFETY: signal 0 probes a pid we spawned; no signal is delivered.
        let rc = unsafe { libc::kill(pid as i32, 0) };
        assert_ne!(rc, 0, "the child must be reaped, not left as a zombie");
    }

    #[tokio::test]
    async fn dropping_a_finished_session_reaps_it() {
        let child = tokio::process::Command::new("/bin/sh")
            .arg("-c")
            .arg("exit 0")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .expect("spawn");
        // Let it exit; Drop's `try_wait` collects the status instead of leaving a
        // zombie for the orphan reaper.
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        let pid = child.id().expect("pid");
        drop(TranscodeSession::from_child(child));
        // SAFETY: signal 0 probes a pid we spawned; no signal is delivered.
        let rc = unsafe { libc::kill(pid as i32, 0) };
        assert_ne!(rc, 0, "a finished session must be reaped on drop");
    }

    #[test]
    fn download_args_tone_map_hdr_source_to_tagged_sdr() {
        let color = crate::color::ColorPlan::for_source(
            true,
            false,
            true,
            &crate::color::SourceColor::new(
                Some("smpte2084"),
                Some("bt2020"),
                Some("bt2020nc"),
                Some("tv"),
                Some("yuv420p10le"),
                None,
            ),
        );
        let mut spec = spec(DownloadVideoEncoder {
            name: "libx264",
            input_flags: &[],
            flags: &[],
            filter_suffix: "",
            hardware: false,
        });
        spec.color = &color;
        let args = download_ffmpeg_args(
            &spec,
            Path::new("/media/in.mkv"),
            Path::new("/cache/out.mp4"),
            None,
            2,
        )
        .expect("args");
        let vf_idx = args.iter().position(|a| a == "-vf").expect("-vf");
        assert!(args[vf_idx + 1].contains("zscale=t=linear:npl=100"));
        assert!(args[vf_idx + 1].contains("tonemap=tonemap=hable"));
        assert!(args.windows(2).any(|p| p == ["-color_primaries", "bt709"]));
        assert!(args.windows(2).any(|p| p == ["-color_trc", "bt709"]));
    }

    #[test]
    fn download_args_hdr_passthrough_keeps_10bit_and_tags() {
        let color = crate::color::ColorPlan::for_source(
            true,
            true,
            true,
            &crate::color::SourceColor::new(
                Some("smpte2084"),
                Some("bt2020"),
                Some("bt2020nc"),
                Some("tv"),
                Some("yuv420p10le"),
                None,
            ),
        );
        let mut spec = spec(DownloadVideoEncoder {
            name: "libx265",
            input_flags: &[],
            flags: &[],
            filter_suffix: "",
            hardware: false,
        });
        spec.video_codec = "hevc";
        spec.color = &color;
        let args = download_ffmpeg_args(
            &spec,
            Path::new("/media/in.mkv"),
            Path::new("/cache/out.mp4"),
            None,
            2,
        )
        .expect("args");
        let vf_idx = args.iter().position(|a| a == "-vf").expect("-vf");
        assert!(args[vf_idx + 1].contains("format=yuv420p10le"));
        assert!(!args[vf_idx + 1].contains("tonemap"));
        assert!(args.windows(2).any(|p| p == ["-color_trc", "smpte2084"]));
        assert!(args.windows(2).any(|p| p == ["-color_primaries", "bt2020"]));
    }
}
