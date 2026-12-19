//! Transcode service — capability decisions (direct play / remux / transcode)
//! plus ffmpeg orchestration via an injectable [`TranscodeRunner`], so tests
//! need no real ffmpeg on `PATH`.

use crate::shutdown::ShutdownCoordinator;
use mariner_db::models::technical_info::MediaTechnicalInfo;
use mariner_media::color::ColorPlan;
use mariner_media::hardware::{Mechanism, OutputCodec};
use mariner_media::process::{
    DEFAULT_STOP_POLICY, STDERR_SETTLE_TIMEOUT, StallTracker, StderrHandle, child_cpu_ticks,
};
use mariner_media::transcode::{
    REMUXABLE_SOURCE_CONTAINERS, REMUXABLE_VIDEO_CODECS, audio_encoder_for, build_extra_flags,
    container_args, remuxable_pair, video_encoder_for,
};
use mariner_media::transcode::{
    TranscodeControl, TranscodeError, TranscodeRunner, TranscodeSession,
};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use thiserror::Error;
use tokio::io::AsyncReadExt;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio_util::sync::CancellationToken;

mod color;

// ---------------------------------------------------------------------------
// Public types
// ---------------------------------------------------------------------------

/// One requested output container + codec combination (a single profile, not
/// a matrix of renditions).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranscodeProfile {
    pub container: String,
    /// `None` for audio-only streams.
    pub video_codec: Option<String>,
    /// `None` for video-only streams.
    pub audio_codec: Option<String>,
}

#[derive(Error, Debug)]
#[non_exhaustive]
pub enum TranscodeServiceError {
    #[error(transparent)]
    Runner(#[from] TranscodeError),

    /// The client requested a codec or container we don't know how to encode.
    #[error("unsupported transcode target: {0}")]
    UnsupportedTarget(String),

    /// No transcode slot became free before the acquire deadline.
    #[error("all transcode slots are busy; try again shortly")]
    Busy,

    /// The source needs HDR→SDR tone mapping but this ffmpeg lacks the filters.
    #[error("tone mapping is unavailable: {0}")]
    TonemapUnavailable(String),
}

// ---------------------------------------------------------------------------
// Encoder / container mappings
// ---------------------------------------------------------------------------

/// Default cap on concurrent direct-transcode sessions. The config
/// `streaming.direct_transcode_max_concurrent` overrides it at wiring time.
const MAX_CONCURRENT_TRANSCODES: usize = 2;

const DEFAULT_ACQUIRE_TIMEOUT: Duration = Duration::from_secs(15);
const DEFAULT_STARTUP_TIMEOUT: Duration = Duration::from_secs(10);
const DEFAULT_STALL_TIMEOUT: Duration = Duration::from_secs(300);

/// Transcoding capability: decision logic, ffmpeg flag construction, and the
/// try-hardware-then-software fallback chain. The hardware runner is `None`
/// when no mechanism passed its startup probe.
#[derive(Clone)]
pub struct TranscodeService {
    software_runner: Arc<dyn TranscodeRunner>,
    hardware_runner: Option<Arc<dyn TranscodeRunner>>,
    /// Active mechanism + device index, resolved to encoder names and device
    /// flags at transcode time. `None` when software-only.
    hardware: Option<(Mechanism, u32)>,
    semaphore: Arc<Semaphore>,
    /// Config `streaming.acquire_timeout_seconds`.
    acquire_timeout: Duration,
    /// Config `streaming.startup_timeout_seconds`.
    startup_timeout: Duration,
    /// Config `streaming.producer_stall_timeout_seconds`.
    stall_timeout: Duration,
    /// When wired, every spawned direct transcode gets a watcher that stops
    /// its child (`SIGTERM` → bounded `SIGKILL`) once shutdown begins, even if
    /// the response stream is never polled.
    shutdown: Option<ShutdownCoordinator>,
    /// Config `streaming.tonemap_enabled`.
    tonemap_enabled: bool,
    /// Whether the CPU zscale/tonemap filters probed available at startup.
    tonemap_filters_available: bool,
    /// Hardware codecs whose 10-bit encode passed the startup probe
    /// (hardware-only for streaming HDR).
    hdr_codecs: Vec<OutputCodec>,
}

/// Cancels and aborts the stall watchdog when its lease/stream owner drops.
struct WatchdogGuard {
    cancel: CancellationToken,
    handle: tokio::task::JoinHandle<()>,
}

impl Drop for WatchdogGuard {
    fn drop(&mut self) {
        self.cancel.cancel();
        self.handle.abort();
    }
}

/// The body stream produced by a direct transcode after its first chunk is ready.
#[derive(Debug)]
pub struct TranscodeByteStream {
    rx: tokio::sync::mpsc::Receiver<Result<Vec<u8>, std::io::Error>>,
}

impl futures_util::Stream for TranscodeByteStream {
    type Item = Result<Vec<u8>, std::io::Error>;

    fn poll_next(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        self.rx.poll_recv(cx)
    }
}

/// Owns one direct HTTP transcode for its whole lifetime: the child session,
/// the semaphore permit, the bounded stderr tail, and the armed stall watchdog.
///
/// Dropping the lease cancels the watchdog, stops the child (`TranscodeSession`
/// drop), and only then releases the slot. Callers must keep the lease alive
/// while reading stdout; [`start_stream`](Self::start_stream) transfers that
/// ownership into the response stream.
pub struct TranscodeLease {
    /// Declared first so the watchdog is disarmed before the child is torn down.
    watchdog: WatchdogGuard,
    session: TranscodeSession,
    permit: OwnedSemaphorePermit,
    stdout: Option<tokio::process::ChildStdout>,
    progress: Arc<AtomicU64>,
    cause: Arc<std::sync::Mutex<Option<TranscodeError>>>,
    stderr: StderrHandle,
    startup_timeout: Duration,
    delivered_mode: &'static str,
}

impl std::fmt::Debug for TranscodeLease {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TranscodeLease")
            .field("pid", &self.session.pid())
            .finish()
    }
}

fn take_cause(cause: &std::sync::Mutex<Option<TranscodeError>>) -> Option<TranscodeError> {
    cause
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .take()
}

impl TranscodeLease {
    /// The dynamic range this lease is actually delivering (`sdr`,
    /// `sdr_tone_mapped`, `hdr10`, `hlg`, `sdr10`).
    pub fn delivered_mode(&self) -> &'static str {
        self.delivered_mode
    }

    /// The child pid while it is running.
    pub fn pid(&self) -> Option<u32> {
        self.session.pid()
    }

    /// The bounded stderr tail captured for this child.
    pub fn stderr(&self) -> StderrHandle {
        self.stderr.clone()
    }

    /// Wait for the first stdout chunk (bounded by the shared startup deadline)
    /// and hand the lease to a byte stream. A timeout or early non-zero exit is
    /// returned before any HTTP headers are committed.
    pub async fn start_stream(mut self) -> Result<TranscodeByteStream, TranscodeServiceError> {
        let Some(mut stdout) = self.stdout.take() else {
            return Err(TranscodeServiceError::Runner(TranscodeError::SpawnError(
                "stdout already taken from transcode lease".into(),
            )));
        };
        let mut buf = vec![0u8; 64 * 1024];
        let startup_deadline = tokio::time::Instant::now() + self.startup_timeout;
        let first = match tokio::time::timeout_at(startup_deadline, stdout.read(&mut buf)).await {
            Ok(Ok(0)) => None,
            Ok(Ok(n)) => {
                self.progress.fetch_add(n as u64, Ordering::Relaxed);
                Some(buf[..n].to_vec())
            }
            Ok(Err(e)) => {
                self.watchdog.cancel.cancel();
                let stopped = self.session.control().stop(DEFAULT_STOP_POLICY).await;
                if let Some(outcome) = stopped
                    && !outcome.is_reaped()
                {
                    tracing::warn!(
                        outcome = ?outcome,
                        "direct transcode child could not be reaped after stdout read failure"
                    );
                }
                let stderr = self.stderr.tail_settled(STDERR_SETTLE_TIMEOUT).await;
                let detail = stderr.trim();
                let err = TranscodeError::SpawnError(if detail.is_empty() {
                    format!("failed to read transcode stdout: {e}")
                } else {
                    format!("failed to read transcode stdout: {e}; stderr: {detail}")
                });
                tracing::warn!(error = %err, "direct transcode stdout read failed");
                return Err(TranscodeServiceError::Runner(err));
            }
            Err(_) => {
                self.watchdog.cancel.cancel();
                let stopped = self.session.control().stop(DEFAULT_STOP_POLICY).await;
                if let Some(outcome) = stopped
                    && !outcome.is_reaped()
                {
                    tracing::warn!(
                        outcome = ?outcome,
                        "stalled direct transcode child could not be reaped"
                    );
                }
                let stderr = self.stderr.tail_settled(STDERR_SETTLE_TIMEOUT).await;
                let err = TranscodeError::Stalled {
                    stderr: stderr.trim().to_owned(),
                };
                tracing::warn!(
                    timeout_s = self.startup_timeout.as_secs(),
                    stderr = %stderr,
                    "direct transcode startup stalled (no first output); stopped"
                );
                return Err(TranscodeServiceError::Runner(err));
            }
        };

        if first.is_none() {
            self.watchdog.cancel.cancel();
            if let Some(err) = take_cause(&self.cause) {
                return Err(TranscodeServiceError::Runner(err));
            }
            // stdout closed early; the child still gets the shared startup
            // deadline to exit so a stuck child cannot pin the permit.
            let status =
                match tokio::time::timeout_at(startup_deadline, self.session.wait_exit()).await {
                    Ok(status) => status,
                    Err(_) => {
                        let stopped = self.session.control().stop(DEFAULT_STOP_POLICY).await;
                        if let Some(outcome) = stopped
                            && !outcome.is_reaped()
                        {
                            tracing::warn!(
                                outcome = ?outcome,
                                "direct transcode child could not be reaped after early stdout EOF"
                            );
                        }
                        let stderr = self.stderr.tail_settled(STDERR_SETTLE_TIMEOUT).await;
                        let err = TranscodeError::Stalled {
                            stderr: stderr.trim().to_owned(),
                        };
                        tracing::warn!(
                            timeout_s = self.startup_timeout.as_secs(),
                            stderr = %stderr,
                            "direct transcode closed stdout without exiting; stopped"
                        );
                        return Err(TranscodeServiceError::Runner(err));
                    }
                };
            if let Some(err) = take_cause(&self.cause) {
                return Err(TranscodeServiceError::Runner(err));
            }
            match status {
                Some(Err(e)) => {
                    let err = TranscodeError::SpawnError(format!("transcode wait failed: {e}"));
                    tracing::warn!(error = %err, "direct transcode child wait failed");
                    return Err(TranscodeServiceError::Runner(err));
                }
                Some(Ok(status)) if !status.success() => {
                    let stderr = self.stderr.tail_settled(STDERR_SETTLE_TIMEOUT).await;
                    let err = TranscodeError::TranscodeFailed {
                        status: status.to_string(),
                        stderr: stderr.trim().to_owned(),
                    };
                    tracing::warn!(error = %err, "direct transcode exited before producing output");
                    return Err(TranscodeServiceError::Runner(err));
                }
                Some(Ok(_)) => {
                    // Clean zero-byte output: empty body, lease drops immediately.
                    let (tx, rx) = tokio::sync::mpsc::channel(1);
                    drop(tx);
                    return Ok(TranscodeByteStream { rx });
                }
                None => {
                    tracing::warn!("direct transcode child was stopped before producing output");
                    return Err(TranscodeServiceError::Runner(TranscodeError::Cancelled));
                }
            }
        }

        // Transfer ownership into the pump task; dropping the receiver closes the
        // channel, which exits the pump, drops the lease, kills the child, and
        // releases the permit.
        let TranscodeLease {
            watchdog,
            session,
            permit,
            stdout: _,
            progress,
            cause,
            stderr,
            startup_timeout: _,
            delivered_mode: _,
        } = self;
        let control = session.control();
        let (tx, rx) = tokio::sync::mpsc::channel::<Result<Vec<u8>, std::io::Error>>(8);
        tokio::spawn(async move {
            let _lease_parts = (watchdog, session, permit);
            if let Some(chunk) = first
                && tx.send(Ok(chunk)).await.is_err()
            {
                return;
            }
            loop {
                tokio::select! {
                    _ = tx.closed() => return,
                    read = stdout.read(&mut buf) => {
                        match read {
                            Ok(0) => break,
                            Ok(n) => {
                                progress.fetch_add(n as u64, Ordering::Relaxed);
                                if tx.send(Ok(buf[..n].to_vec())).await.is_err() {
                                    return;
                                }
                            }
                            Err(e) => {
                                tracing::warn!(error = %e, "direct transcode stdout read failed");
                                let _ = tx.send(Err(std::io::Error::other("transcode stream failed"))).await;
                                return;
                            }
                        }
                    }
                }
            }
            if let Some(err) = take_cause(&cause) {
                tracing::warn!(error = %err, "direct transcode stalled; closing stream");
                let _ = tx
                    .send(Err(std::io::Error::other("transcode stalled")))
                    .await;
                return;
            }
            let status = tokio::select! {
                _ = tx.closed() => return,
                status = control.wait_exit() => status,
            };
            if let Some(err) = take_cause(&cause) {
                tracing::warn!(error = %err, "direct transcode stalled; closing stream");
                let _ = tx
                    .send(Err(std::io::Error::other("transcode stalled")))
                    .await;
                return;
            }
            match status {
                Some(Ok(s)) if s.success() => {}
                Some(Ok(s)) => {
                    let stderr = stderr.tail_settled(STDERR_SETTLE_TIMEOUT).await;
                    let err = TranscodeError::TranscodeFailed {
                        status: s.to_string(),
                        stderr: stderr.trim().to_owned(),
                    };
                    tracing::warn!(error = %err, "direct transcode exited with error");
                    let _ = tx
                        .send(Err(std::io::Error::other("transcode failed")))
                        .await;
                }
                Some(Err(e)) => {
                    tracing::warn!(error = %e, "direct transcode child wait failed");
                    let _ = tx
                        .send(Err(std::io::Error::other("transcode failed")))
                        .await;
                }
                None => {
                    tracing::warn!("direct transcode child was stopped before exit");
                    let _ = tx
                        .send(Err(std::io::Error::other("transcode stopped")))
                        .await;
                }
            }
        });
        Ok(TranscodeByteStream { rx })
    }
}

/// Map a requested codec to the software encoder this artifact ships. VP8/VP9
/// map to libvpx, which the bundled ffmpeg does not build, so reject them up
/// front with a 422 instead of spawning a missing encoder and returning a 500.
fn direct_video_encoder(codec: &str) -> Result<&'static str, TranscodeServiceError> {
    let encoder = video_encoder_for(codec).ok_or_else(|| {
        TranscodeServiceError::UnsupportedTarget(format!("video codec '{codec}'"))
    })?;
    if encoder == "libvpx" || encoder == "libvpx-vp9" {
        return Err(TranscodeServiceError::UnsupportedTarget(format!(
            "video codec '{codec}' (software VP8/VP9 encoding is not built; use h264, hevc or av1)"
        )));
    }
    Ok(encoder)
}

impl TranscodeService {
    /// Software-only service, used when hardware acceleration is unavailable
    /// or under test.
    pub fn new(runner: Arc<dyn TranscodeRunner>) -> Self {
        Self {
            software_runner: runner,
            hardware_runner: None,
            hardware: None,
            semaphore: Arc::new(Semaphore::new(MAX_CONCURRENT_TRANSCODES)),
            acquire_timeout: DEFAULT_ACQUIRE_TIMEOUT,
            startup_timeout: DEFAULT_STARTUP_TIMEOUT,
            stall_timeout: DEFAULT_STALL_TIMEOUT,
            shutdown: None,
            tonemap_enabled: true,
            tonemap_filters_available: true,
            hdr_codecs: Vec::new(),
        }
    }

    /// Configure tone-mapping and hardware 10-bit capability from startup probes.
    pub fn with_tonemap(
        mut self,
        enabled: bool,
        filters_available: bool,
        hdr_codecs: Vec<OutputCodec>,
    ) -> Self {
        self.tonemap_enabled = enabled;
        self.tonemap_filters_available = filters_available;
        self.hdr_codecs = hdr_codecs;
        self
    }

    /// Whether the direct-transcode path can offer HDR/10-bit for `codec`.
    pub fn hdr_codec_available(&self, codec: &str) -> bool {
        self.tonemap_enabled
            && matches!(codec.to_ascii_lowercase().as_str(), "hevc" | "h265" | "av1")
            && !self.hdr_codecs.is_empty()
    }

    /// Best hardware HDR output codec available for direct transcode, if any.
    pub fn hdr_output_codec(&self) -> Option<&'static str> {
        if !self.tonemap_enabled {
            return None;
        }
        self.hdr_codecs.first().map(|codec| codec.label())
    }

    /// Attach the root shutdown coordinator: a transcode's child is stopped by
    /// a watcher when shutdown begins, whether or not the response stream is
    /// still polled.
    pub fn with_shutdown(mut self, coordinator: ShutdownCoordinator) -> Self {
        self.shutdown = Some(coordinator);
        self
    }

    /// Apply the shared `[streaming]` lifecycle limits (all restart-required).
    pub fn with_streaming_limits(
        mut self,
        max_concurrent: usize,
        acquire_timeout: Duration,
        startup_timeout: Duration,
        stall_timeout: Duration,
    ) -> Self {
        self.semaphore = Arc::new(Semaphore::new(max_concurrent.max(1)));
        self.acquire_timeout = acquire_timeout;
        self.startup_timeout = startup_timeout;
        self.stall_timeout = stall_timeout;
        self
    }

    /// Register a shutdown watcher for one live session. It exits as soon as
    /// the session is dropped, so normal playback leaves no long-lived task.
    fn watch_transcode(&self, session: &TranscodeSession) {
        let Some(coordinator) = self.shutdown.clone() else {
            return;
        };
        let token = coordinator.token();
        let control = session.control();
        coordinator.spawn("direct-transcode", async move {
            tokio::select! {
                _ = token.cancelled() => {}
                _ = control.released() => return,
            }
            match control.stop(DEFAULT_STOP_POLICY).await {
                Some(outcome) if !outcome.is_reaped() => {
                    tracing::warn!(
                        outcome = ?outcome,
                        "direct transcode child could not be reaped during shutdown"
                    );
                }
                _ => {}
            }
        });
    }

    /// Service with both runners for the given mechanism; `start_transcode`
    /// tries the hardware runner first and falls back to software on failure.
    pub fn with_hardware(
        software: Arc<dyn TranscodeRunner>,
        hardware: Arc<dyn TranscodeRunner>,
        mechanism: Mechanism,
        device: u32,
    ) -> Self {
        Self {
            software_runner: software,
            hardware_runner: Some(hardware),
            hardware: Some((mechanism, device)),
            semaphore: Arc::new(Semaphore::new(MAX_CONCURRENT_TRANSCODES)),
            acquire_timeout: DEFAULT_ACQUIRE_TIMEOUT,
            startup_timeout: DEFAULT_STARTUP_TIMEOUT,
            stall_timeout: DEFAULT_STALL_TIMEOUT,
            shutdown: None,
            tonemap_enabled: true,
            tonemap_filters_available: true,
            hdr_codecs: Vec::new(),
        }
    }

    /// Service using the default ffmpeg runner from `PATH`, software-only.
    pub fn with_default_runner() -> Self {
        Self::new(Arc::new(mariner_media::transcode::FfmpegRunner::new()))
    }

    /// Can a source with `source` tech info be served directly to a client
    /// that only supports `profile`? Container and both codecs must match
    /// case-insensitively; no probe data returns `true` because direct play is
    /// the safe fallback when there is nothing to compare.
    pub fn can_direct_play(
        source: Option<&MediaTechnicalInfo>,
        profile: &TranscodeProfile,
    ) -> bool {
        let tech = match source {
            Some(t) => t,
            // No probe data — can't compare. Direct play is the safe default.
            None => return true,
        };

        // Probe containers are comma-separated tokens (e.g. "mov,mp4,m4a,...").
        let container_match = tech
            .container
            .as_deref()
            .unwrap_or("")
            .split(',')
            .any(|t| t.trim().eq_ignore_ascii_case(&profile.container));

        if !container_match {
            return false;
        }

        let video_match = match (&tech.video_codec, &profile.video_codec) {
            (None, None) => true,
            (Some(src), Some(prof)) => src.eq_ignore_ascii_case(prof),
            _ => false, // one has video, the other doesn't
        };

        if !video_match {
            return false;
        }

        match (&tech.audio_codec, &profile.audio_codec) {
            (None, None) => true,
            (Some(src), Some(prof)) => src.eq_ignore_ascii_case(prof),
            _ => false,
        }
    }

    /// Can the source be remuxed (`-c copy`, no re-encode) into the profile's
    /// container? This sits between direct play and transcode: the browser can
    /// decode the codecs but not the container (e.g. h264/aac in matroska).
    /// Returns `false` for non-mp4 targets, sources that already direct-play,
    /// and codec pairs outside the whitelist (see [`remuxable_pair`]).
    pub fn can_remux(source: Option<&MediaTechnicalInfo>, profile: &TranscodeProfile) -> bool {
        let tech = match source {
            Some(t) => t,
            // Remux needs the codecs to decide; no probe data means transcode.
            None => return false,
        };

        // The remux target is always a fragmented MP4.
        if !profile.container.eq_ignore_ascii_case("mp4") {
            return false;
        }

        // A source whose tokens include mp4/mov already direct-plays, so it
        // must never be a remux candidate: the decision layer stays
        // self-consistent even if a caller skips the direct-play check.
        let container = tech.container.as_deref().unwrap_or("");
        let mut remuxable_container = false;
        for token in container.split(',').map(str::trim) {
            if token.eq_ignore_ascii_case("mp4") || token.eq_ignore_ascii_case("mov") {
                return false;
            }
            if REMUXABLE_SOURCE_CONTAINERS
                .iter()
                .any(|c| token.eq_ignore_ascii_case(c))
            {
                remuxable_container = true;
            }
        }
        if !remuxable_container {
            return false;
        }

        // A stream copy cannot convert codecs, so the profile's target codec
        // must equal the source's and be on the browser-safe whitelist.
        let (Some(src_video), Some(prof_video)) = (&tech.video_codec, &profile.video_codec) else {
            return false;
        };
        if !src_video.eq_ignore_ascii_case(prof_video)
            || !REMUXABLE_VIDEO_CODECS
                .iter()
                .any(|c| src_video.eq_ignore_ascii_case(c))
        {
            return false;
        }

        // Audio must match too: both present, or both absent for a video-only
        // remux.
        match (&tech.audio_codec, &profile.audio_codec) {
            (None, None) => true,
            (Some(src_audio), Some(prof_audio)) => {
                src_audio.eq_ignore_ascii_case(prof_audio)
                    && remuxable_pair(src_video, Some(src_audio))
            }
            _ => false,
        }
    }

    /// Content type for a profile; audio profiles (no video codec) get
    /// `audio/*`, e.g. `?container=mp4&audio_codec=aac` → `audio/mp4`.
    pub fn content_type_for(profile: &TranscodeProfile) -> &'static str {
        let has_video = profile.video_codec.is_some();
        match profile.container.to_lowercase().as_str() {
            "mp4" if has_video => "video/mp4",
            "mp4" => "audio/mp4",
            "webm" if has_video => "video/webm",
            "webm" => "audio/webm",
            "mkv" => "video/x-matroska",
            "ogg" if has_video => "video/ogg",
            "ogg" => "audio/ogg",
            _ => "application/octet-stream",
        }
    }

    /// Resolve encoders and container flags, acquire a slot within the shared
    /// acquire deadline, then try hardware (if codec-compatible) before
    /// software. Returns a lease that owns the permit/child/watchdog lifetime.
    /// `start_seconds` > 0 fast-seeks so an anchored session resumes at the
    /// playhead; `audio_channels` caps the AAC re-encode at 6ch.
    pub async fn start_transcode(
        &self,
        input: &Path,
        profile: &TranscodeProfile,
        start_seconds: f64,
        audio_channels: Option<i64>,
    ) -> Result<TranscodeLease, TranscodeServiceError> {
        self.start_transcode_with_color(input, profile, start_seconds, audio_channels, None, false)
            .await
    }

    /// Start a direct transcode with the source probe metadata and an optional
    /// explicit HDR/10-bit request.
    pub async fn start_transcode_with_color(
        &self,
        input: &Path,
        profile: &TranscodeProfile,
        start_seconds: f64,
        audio_channels: Option<i64>,
        tech_info: Option<&MediaTechnicalInfo>,
        hdr_requested: bool,
    ) -> Result<TranscodeLease, TranscodeServiceError> {
        // Refuse new work once the root shutdown has begun: the child would be
        // killed by the same shutdown before it streamed a byte.
        if self
            .shutdown
            .as_ref()
            .is_some_and(crate::shutdown::ShutdownCoordinator::is_shutting_down)
        {
            return Err(TranscodeServiceError::Runner(TranscodeError::Cancelled));
        }

        // Validate the requested target before touching the slot pool so an
        // unsupported profile can never consume or wait on a permit.
        let (container_fmt, base_flags) = container_args(&profile.container).ok_or_else(|| {
            TranscodeServiceError::UnsupportedTarget(format!("container '{}'", profile.container))
        })?;
        let sw_video_enc = match &profile.video_codec {
            Some(vc) => direct_video_encoder(vc)?,
            None => "",
        };
        let audio_enc = match &profile.audio_codec {
            Some(ac) => audio_encoder_for(ac).ok_or_else(|| {
                TranscodeServiceError::UnsupportedTarget(format!("audio codec '{}'", ac))
            })?,
            None => "",
        };
        let extra_flags = build_extra_flags(base_flags, sw_video_enc, audio_enc, audio_channels);
        let video_codec = profile.video_codec.as_deref().unwrap_or("");
        let high_bit_depth = tech_info.is_some_and(|info| {
            mariner_types::is_high_bit_depth_pix_fmt(info.video_pix_fmt.as_deref())
                || mariner_types::is_hdr_transfer(info.color_transfer.as_deref())
                || info.dolby_vision_profile.is_some()
        });
        let ten_bit_possible = hdr_requested
            && matches!(
                video_codec.to_ascii_lowercase().as_str(),
                "hevc" | "h265" | "av1"
            )
            && self.hardware.is_some()
            && self.hdr_codecs.iter().any(|codec| {
                codec
                    .label()
                    .eq_ignore_ascii_case(if video_codec.eq_ignore_ascii_case("h265") {
                        "hevc"
                    } else {
                        video_codec
                    })
            });
        let color_plan = ColorPlan::for_source(
            self.tonemap_enabled,
            hdr_requested,
            ten_bit_possible,
            tech_info.and_then(|t| t.color_transfer.as_deref()),
            tech_info.and_then(|t| t.color_primaries.as_deref()),
            tech_info.and_then(|t| t.color_space.as_deref()),
            tech_info.and_then(|t| t.color_range.as_deref()),
            high_bit_depth,
            tech_info.and_then(|t| t.dolby_vision_profile),
        );
        if color_plan.tone_maps() && !self.tonemap_filters_available {
            return Err(TranscodeServiceError::TonemapUnavailable(
                "ffmpeg is missing the zscale/tonemap filters".to_owned(),
            ));
        }
        let delivered_mode = color_plan.delivered_mode();

        let permit =
            tokio::time::timeout(self.acquire_timeout, self.semaphore.clone().acquire_owned())
                .await
                .map_err(|_| TranscodeServiceError::Busy)?
                .map_err(|_| {
                    TranscodeServiceError::Runner(TranscodeError::SpawnError(
                        "transcode semaphore closed".into(),
                    ))
                })?;

        // Try hardware if available and codec-compatible. `hardware` is always
        // set whenever `hardware_runner` is (they're built together), so
        // resolve both in one match.
        if let (Some(hw), Some((mechanism, device))) =
            (self.hardware_runner.as_ref(), self.hardware)
            && let Some((hw_video, hw_input_flags, hw_flags)) =
                color::hardware_encoder_for_color(sw_video_enc, mechanism, device, &color_plan)
        {
            // Device flags are runtime strings (e.g. the resolved
            // `-vaapi_device` path) that outlive the call, so build owned
            // values and borrow them into the runner.
            let input_refs: Vec<&str> = hw_input_flags.iter().map(|s| s.as_str()).collect();
            let mut flags: Vec<String> = extra_flags.iter().map(|s| s.to_string()).collect();
            color::push_color_tags(&mut flags, &color_plan);
            flags.extend(hw_flags);
            let flag_refs: Vec<&str> = flags.iter().map(|s| s.as_str()).collect();
            match hw
                .run(
                    input,
                    &input_refs,
                    &hw_video,
                    audio_enc,
                    container_fmt,
                    &flag_refs,
                    start_seconds,
                )
                .await
            {
                Ok(session) => {
                    return self.make_lease(session, permit, delivered_mode);
                }
                Err(e) => {
                    tracing::warn!(
                        mechanism = mechanism.label(),
                        error = %e,
                        "hardware transcode failed, falling back to software"
                    );
                }
            }
        }

        // Software path (also the fallback). No pre-input device flags.
        let mut sw_flags: Vec<String> = extra_flags.iter().map(|s| s.to_string()).collect();
        if let Some(filter) = color::software_color_filter(&color_plan) {
            sw_flags.push("-vf".into());
            sw_flags.push(filter);
        }
        color::push_color_tags(&mut sw_flags, &color_plan);
        let sw_flag_refs: Vec<&str> = sw_flags.iter().map(String::as_str).collect();
        let session = self
            .software_runner
            .run(
                input,
                &[],
                sw_video_enc,
                audio_enc,
                container_fmt,
                &sw_flag_refs,
                start_seconds,
            )
            .await
            .map_err(TranscodeServiceError::from)?;
        self.make_lease(session, permit, delivered_mode)
    }

    fn make_lease(
        &self,
        mut session: TranscodeSession,
        permit: OwnedSemaphorePermit,
        delivered_mode: &'static str,
    ) -> Result<TranscodeLease, TranscodeServiceError> {
        let stdout = session.take_stdout().map_err(TranscodeServiceError::from)?;
        let progress = Arc::new(AtomicU64::new(0));
        let cause = Arc::new(std::sync::Mutex::new(None));
        let watchdog = self.spawn_stall_watchdog(&session, progress.clone(), cause.clone());
        self.watch_transcode(&session);
        let stderr = session.stderr();
        Ok(TranscodeLease {
            watchdog,
            session,
            permit,
            stdout: Some(stdout),
            progress,
            cause,
            stderr,
            startup_timeout: self.startup_timeout,
            delivered_mode,
        })
    }

    fn spawn_stall_watchdog(
        &self,
        session: &TranscodeSession,
        progress: Arc<AtomicU64>,
        cause: Arc<std::sync::Mutex<Option<TranscodeError>>>,
    ) -> WatchdogGuard {
        let timeout = self.stall_timeout;
        let cancel = CancellationToken::new();
        let token = cancel.clone();
        let control: Arc<TranscodeControl> = session.control();
        let stderr = session.stderr();
        let pid = session.pid();
        let handle = tokio::spawn(async move {
            let Some(pid) = pid else {
                return;
            };
            let mut tracker = StallTracker::<u64>::new(timeout);
            let mut tick = tokio::time::interval(StallTracker::<u64>::poll_interval(timeout));
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tokio::select! {
                    _ = token.cancelled() => return,
                    _ = tick.tick() => {
                        let bytes = progress.load(Ordering::Relaxed);
                        let cpu = child_cpu_ticks(pid).await;
                        if tracker.observe(Instant::now(), bytes, cpu) {
                            // Record the stall before stopping so the stream pump sees
                            // the cause the moment stdout reaches EOF; settle the full
                            // stderr tail afterwards.
                            let early_stderr = stderr.tail().await;
                            *cause
                                .lock()
                                .unwrap_or_else(|poisoned| poisoned.into_inner()) =
                                Some(TranscodeError::Stalled {
                                    stderr: early_stderr.trim().to_owned(),
                                });
                            let stopped = control.stop(DEFAULT_STOP_POLICY).await;
                            if let Some(outcome) = stopped
                                && !outcome.is_reaped()
                            {
                                tracing::warn!(
                                    outcome = ?outcome,
                                    "stalled direct transcode child could not be reaped"
                                );
                            }
                            let stderr = stderr.tail_settled(STDERR_SETTLE_TIMEOUT).await;
                            tracing::warn!(
                                timeout_s = timeout.as_secs(),
                                stderr = %stderr,
                                "direct transcode stalled (no output or CPU progress); stopped"
                            );
                            *cause
                                .lock()
                                .unwrap_or_else(|poisoned| poisoned.into_inner()) =
                                Some(TranscodeError::Stalled {
                                    stderr: stderr.trim().to_owned(),
                                });
                            return;
                        }
                    }
                }
            }
        });
        WatchdogGuard { cancel, handle }
    }
}

// ---------------------------------------------------------------------------
// Hardware encoder mapping
// ---------------------------------------------------------------------------

/// Map a software encoder name (`"libx264"`, already resolved via
/// [`video_encoder_for`]) to its NVENC equivalent; `None` for codecs NVENC
/// cannot encode (vp8, vp9).
pub(crate) fn nvenc_video_encoder_for(sw_encoder: &str) -> Option<&'static str> {
    match sw_encoder {
        "libx264" => Some("h264_nvenc"),
        "libx265" => Some("hevc_nvenc"),
        "libaom-av1" => Some("av1_nvenc"),
        _ => None,
    }
}

/// Hardware encoder identity for the direct-transcode path, as
/// `(encoder_name, pre_input_flags, extra_flags)`. Pre-input flags (VAAPI's
/// `-vaapi_device`) must precede `-i`; extra flags (NVENC's `-gpu`, VAAPI's
/// `format=nv12,hwupload` upload filter) ride the output section. `None` when
/// the mechanism/codec has no wiring, so the caller falls back to software.
pub(crate) fn hardware_encoder_for(
    sw_encoder: &str,
    mechanism: Mechanism,
    device: u32,
) -> Option<(String, Vec<String>, Vec<String>)> {
    let (name, input_flags, flags) = match mechanism {
        Mechanism::Nvenc => (
            nvenc_video_encoder_for(sw_encoder)?,
            Vec::new(),
            vec!["-gpu".into(), device.to_string()],
        ),
        Mechanism::Vaapi => (
            vaapi_video_encoder_for(sw_encoder)?,
            vec![
                "-vaapi_device".into(),
                mariner_media::hardware::vaapi_device(device),
            ],
            vec!["-vf".into(), "format=nv12,hwupload".into()],
        ),
        // V4L2 M2M takes CPU frames directly (no hwupload, no device flag);
        // ffmpeg auto-selects the /dev/video* node. Only wired for H.264.
        Mechanism::V4L2M2M => (
            v4l2_m2m_video_encoder_for(sw_encoder)?,
            Vec::new(),
            Vec::new(),
        ),
        _ => return None,
    };
    Some((name.to_string(), input_flags, flags))
}

/// Map a resolved software encoder name to its VAAPI equivalent.
pub(crate) fn vaapi_video_encoder_for(sw_encoder: &str) -> Option<&'static str> {
    match sw_encoder {
        "libx264" => Some("h264_vaapi"),
        "libx265" => Some("hevc_vaapi"),
        "libaom-av1" => Some("av1_vaapi"),
        _ => None,
    }
}

/// Map a software encoder to its V4L2 memory-to-memory equivalent (Raspberry
/// Pi / ARM SoCs). `h264_v4l2m2m` is the widely supported path, so only H.264
/// is wired; other codecs fall back to software.
pub(crate) fn v4l2_m2m_video_encoder_for(sw_encoder: &str) -> Option<&'static str> {
    match sw_encoder {
        "libx264" => Some("h264_v4l2m2m"),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use mariner_db::models::technical_info::MediaTechnicalInfo;
    use mariner_media::transcode::{StubTranscodeRunner, TranscodeRunner, TranscodeSession};
    use std::sync::Arc;
    #[allow(unused_imports)]
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn probe(container: &str, video: &str, audio: &str) -> MediaTechnicalInfo {
        MediaTechnicalInfo {
            id: crate::MediaTechnicalInfoId::new(),
            media_item_id: crate::ItemId::new(),
            container: Some(container.to_owned()),
            video_codec: Some(video.to_owned()),
            video_profile: None,
            video_pix_fmt: None,
            color_transfer: None,
            color_primaries: None,
            color_space: None,
            color_range: None,
            mastering_display: None,
            max_content_light_level: None,
            max_frame_average_light_level: None,
            dolby_vision_profile: None,
            dolby_vision_level: None,
            audio_codec: Some(audio.to_owned()),
            audio_channels: None,
            audio_sample_rate: None,
            resolution_width: Some(1920),
            resolution_height: Some(1080),
            video_frame_rate: None,
            duration_seconds: Some(120.0),
            created_at: 1,
            updated_at: 1,
        }
    }

    #[test]
    fn can_direct_play_exact_match() {
        let src = probe("mov,mp4,m4a,3gp,3g2,mj2", "h264", "aac");
        let profile = TranscodeProfile {
            container: "mp4".into(),
            video_codec: Some("h264".into()),
            audio_codec: Some("aac".into()),
        };
        assert!(TranscodeService::can_direct_play(Some(&src), &profile));
    }

    #[test]
    fn can_direct_play_container_mismatch() {
        let src = probe("matroska,webm", "h264", "aac");
        let profile = TranscodeProfile {
            container: "mp4".into(),
            video_codec: Some("h264".into()),
            audio_codec: Some("aac".into()),
        };
        assert!(!TranscodeService::can_direct_play(Some(&src), &profile));
    }

    #[test]
    fn can_direct_play_video_codec_mismatch() {
        let src = probe("mov,mp4,m4a,3gp,3g2,mj2", "h265", "aac");
        let profile = TranscodeProfile {
            container: "mp4".into(),
            video_codec: Some("h264".into()),
            audio_codec: Some("aac".into()),
        };
        assert!(!TranscodeService::can_direct_play(Some(&src), &profile));
    }

    #[test]
    fn can_direct_play_audio_codec_mismatch() {
        let src = probe("mov,mp4,m4a,3gp,3g2,mj2", "h264", "ac3");
        let profile = TranscodeProfile {
            container: "mp4".into(),
            video_codec: Some("h264".into()),
            audio_codec: Some("aac".into()),
        };
        assert!(!TranscodeService::can_direct_play(Some(&src), &profile));
    }

    #[test]
    fn can_direct_play_case_insensitive() {
        let src = probe("mov,mp4,m4a,3gp,3g2,mj2", "H264", "AAC");
        let profile = TranscodeProfile {
            container: "MP4".into(),
            video_codec: Some("h264".into()),
            audio_codec: Some("aac".into()),
        };
        assert!(TranscodeService::can_direct_play(Some(&src), &profile));
    }

    #[test]
    fn can_direct_play_container_comma_split() {
        let src = probe("matroska,webm", "h264", "aac");
        let profile = TranscodeProfile {
            container: "webm".into(),
            video_codec: Some("h264".into()),
            audio_codec: Some("aac".into()),
        };
        assert!(TranscodeService::can_direct_play(Some(&src), &profile));
    }

    #[test]
    fn can_direct_play_no_probe_data() {
        let profile = TranscodeProfile {
            container: "mp4".into(),
            video_codec: Some("h264".into()),
            audio_codec: Some("aac".into()),
        };
        assert!(TranscodeService::can_direct_play(None, &profile));
    }

    #[test]
    fn can_direct_play_audio_only_source_video_profile() {
        let mut src = probe("mov,mp4,m4a,3gp,3g2,mj2", "h264", "aac");
        src.video_codec = None;
        let profile = TranscodeProfile {
            container: "mp4".into(),
            video_codec: Some("h264".into()),
            audio_codec: Some("aac".into()),
        };
        assert!(!TranscodeService::can_direct_play(Some(&src), &profile));
    }

    #[test]
    fn can_direct_play_video_only_source_audio_profile() {
        let mut src = probe("mov,mp4,m4a,3gp,3g2,mj2", "h264", "aac");
        src.audio_codec = None;
        let profile = TranscodeProfile {
            container: "mp4".into(),
            video_codec: Some("h264".into()),
            audio_codec: Some("aac".into()),
        };
        assert!(!TranscodeService::can_direct_play(Some(&src), &profile));
    }

    #[test]
    fn can_direct_play_audio_only_match() {
        let mut src = probe("m4a", "h264", "aac");
        src.video_codec = None;
        let profile = TranscodeProfile {
            container: "mp4".into(),
            video_codec: None,
            audio_codec: Some("aac".into()),
        };
        // Container "m4a" not in comma-split "mp4" → mismatch
        assert!(!TranscodeService::can_direct_play(Some(&src), &profile));
    }

    #[test]
    fn can_direct_play_no_container_in_source() {
        let mut src = probe("mov,mp4,m4a,3gp,3g2,mj2", "h264", "aac");
        src.container = None;
        let profile = TranscodeProfile {
            container: "mp4".into(),
            video_codec: Some("h264".into()),
            audio_codec: Some("aac".into()),
        };
        assert!(!TranscodeService::can_direct_play(Some(&src), &profile));
    }

    fn mp4_profile(video: &str, audio: &str) -> TranscodeProfile {
        TranscodeProfile {
            container: "mp4".into(),
            video_codec: Some(video.into()),
            audio_codec: Some(audio.into()),
        }
    }

    #[test]
    fn can_remux_h264_aac_in_mkv() {
        let src = probe("matroska,webm", "h264", "aac");
        assert!(TranscodeService::can_remux(
            Some(&src),
            &mp4_profile("h264", "aac")
        ));
    }

    #[test]
    fn can_remux_hevc_aac_in_avi() {
        let src = probe("avi", "hevc", "aac");
        assert!(TranscodeService::can_remux(
            Some(&src),
            &mp4_profile("hevc", "aac")
        ));
    }

    #[test]
    fn can_remux_vp9_opus_in_flv() {
        let src = probe("flv", "vp9", "opus");
        assert!(TranscodeService::can_remux(
            Some(&src),
            &mp4_profile("vp9", "opus")
        ));
    }

    #[test]
    fn can_remux_av1_opus_in_webm() {
        let src = probe("webm", "av1", "opus");
        assert!(TranscodeService::can_remux(
            Some(&src),
            &mp4_profile("av1", "opus")
        ));
    }

    #[test]
    fn can_remux_h264_mp3_in_mkv() {
        let src = probe("matroska,webm", "h264", "mp3");
        assert!(TranscodeService::can_remux(
            Some(&src),
            &mp4_profile("h264", "mp3")
        ));
    }

    #[test]
    fn can_remux_video_only_h264_in_mkv() {
        let mut src = probe("matroska,webm", "h264", "aac");
        src.audio_codec = None;
        let profile = TranscodeProfile {
            container: "mp4".into(),
            video_codec: Some("h264".into()),
            audio_codec: None,
        };
        assert!(TranscodeService::can_remux(Some(&src), &profile));
    }

    #[test]
    fn can_remux_case_insensitive() {
        let src = probe("MATROSKA,WEBM", "H264", "AAC");
        assert!(TranscodeService::can_remux(
            Some(&src),
            &mp4_profile("h264", "aac")
        ));
    }

    // Negative cases — these must stay on the transcode path.

    #[test]
    fn can_remux_rejects_non_mp4_target() {
        // A client asking for webm output from an mkv is a transcode, not a
        // remux (the remux target is always fMP4).
        let src = probe("matroska,webm", "h264", "aac");
        let profile = TranscodeProfile {
            container: "webm".into(),
            video_codec: Some("h264".into()),
            audio_codec: Some("aac".into()),
        };
        assert!(!TranscodeService::can_remux(Some(&src), &profile));
    }

    #[test]
    fn can_remux_rejects_non_remuxable_container() {
        // mpeg4-in-avi is NOT remuxable: mpeg4 video is not in the mp4
        // browser-playable codec whitelist → transcode.
        let src = probe("avi", "mpeg4", "mp3");
        assert!(!TranscodeService::can_remux(
            Some(&src),
            &mp4_profile("mpeg4", "mp3")
        ));
    }

    #[test]
    fn can_remux_rejects_unknown_container() {
        let src = probe("rm", "h264", "aac");
        assert!(!TranscodeService::can_remux(
            Some(&src),
            &mp4_profile("h264", "aac")
        ));
    }

    #[test]
    fn can_remux_rejects_video_codec_mismatch_with_profile() {
        // `-c copy` cannot convert — the profile video codec must equal the
        // source's. A mismatch means transcode.
        let src = probe("matroska,webm", "hevc", "aac");
        assert!(!TranscodeService::can_remux(
            Some(&src),
            &mp4_profile("h264", "aac")
        ));
    }

    #[test]
    fn can_remux_rejects_audio_codec_mismatch_with_profile() {
        let src = probe("matroska,webm", "h264", "ac3");
        assert!(!TranscodeService::can_remux(
            Some(&src),
            &mp4_profile("h264", "aac")
        ));
    }

    #[test]
    fn can_remux_rejects_non_whitelisted_video_codec() {
        // h264/HEVC/AV1/VP9 only — e.g. VC-1 in mkv stays a transcode.
        let src = probe("matroska,webm", "vc1", "aac");
        assert!(!TranscodeService::can_remux(
            Some(&src),
            &mp4_profile("vc1", "aac")
        ));
    }

    #[test]
    fn can_remux_rejects_non_whitelisted_audio_pair() {
        // dts-in-mkv is not browser-playable in mp4 → transcode.
        let src = probe("matroska,webm", "h264", "dts");
        assert!(!TranscodeService::can_remux(
            Some(&src),
            &mp4_profile("h264", "dts")
        ));
    }

    #[test]
    fn can_remux_rejects_audio_only_source() {
        // No video stream → nothing to remux (audio-only sources direct-play
        // as mp4/m4a when compatible).
        let mut src = probe("matroska,webm", "h264", "aac");
        src.video_codec = None;
        assert!(!TranscodeService::can_remux(
            Some(&src),
            &mp4_profile("h264", "aac")
        ));
    }

    #[test]
    fn can_remux_no_probe_data() {
        // No probe data → can't confirm the codecs → transcode (direct play
        // is the no-probe default, remux is not).
        assert!(!TranscodeService::can_remux(
            None,
            &mp4_profile("h264", "aac")
        ));
    }

    #[test]
    fn can_remux_rejects_mp4_source() {
        // A source whose tokens already include mp4 direct-plays — remux is
        // only reached after direct play fails, so this is a guard, not a
        // reachable branch.
        let src = probe("mov,mp4,m4a,3gp,3g2,mj2", "h264", "aac");
        assert!(!TranscodeService::can_remux(
            Some(&src),
            &mp4_profile("h264", "aac")
        ));
    }

    #[tokio::test]
    async fn unsupported_container_returns_error() {
        let service = TranscodeService::new(Arc::new(StubTranscodeRunner));
        let profile = TranscodeProfile {
            container: "avi".into(),
            video_codec: Some("h264".into()),
            audio_codec: Some("aac".into()),
        };
        let err = service
            .start_transcode(Path::new("/nonexistent"), &profile, 0.0, None)
            .await
            .expect_err("should fail");
        match err {
            TranscodeServiceError::UnsupportedTarget(_) => {}
            other => panic!("expected UnsupportedTarget, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn unsupported_video_codec_returns_error() {
        let service = TranscodeService::new(Arc::new(StubTranscodeRunner));
        let profile = TranscodeProfile {
            container: "mp4".into(),
            video_codec: Some("prores".into()),
            audio_codec: Some("aac".into()),
        };
        let err = service
            .start_transcode(Path::new("/nonexistent"), &profile, 0.0, None)
            .await
            .expect_err("should fail");
        match err {
            TranscodeServiceError::UnsupportedTarget(_) => {}
            other => panic!("expected UnsupportedTarget, got {other:?}"),
        }
    }

    #[test]
    fn content_type_for_mp4() {
        let profile = TranscodeProfile {
            container: "mp4".into(),
            video_codec: Some("h264".into()),
            audio_codec: None,
        };
        assert_eq!(TranscodeService::content_type_for(&profile), "video/mp4");
    }

    #[test]
    fn content_type_for_mp4_audio_only() {
        let profile = TranscodeProfile {
            container: "mp4".into(),
            video_codec: None,
            audio_codec: Some("aac".into()),
        };
        assert_eq!(TranscodeService::content_type_for(&profile), "audio/mp4");
    }

    #[test]
    fn content_type_for_webm() {
        let profile = TranscodeProfile {
            container: "webm".into(),
            video_codec: Some("vp9".into()),
            audio_codec: None,
        };
        assert_eq!(TranscodeService::content_type_for(&profile), "video/webm");
    }

    #[test]
    fn content_type_for_ogg_audio_only() {
        let profile = TranscodeProfile {
            container: "ogg".into(),
            video_codec: None,
            audio_codec: Some("opus".into()),
        };
        assert_eq!(TranscodeService::content_type_for(&profile), "audio/ogg");
    }

    #[test]
    fn content_type_for_unknown_container() {
        let profile = TranscodeProfile {
            container: "xyz".into(),
            video_codec: None,
            audio_codec: None,
        };
        assert_eq!(
            TranscodeService::content_type_for(&profile),
            "application/octet-stream"
        );
    }

    #[test]
    fn nvenc_encoder_h264() {
        assert_eq!(nvenc_video_encoder_for("libx264"), Some("h264_nvenc"));
    }

    #[test]
    fn nvenc_encoder_hevc() {
        assert_eq!(nvenc_video_encoder_for("libx265"), Some("hevc_nvenc"));
    }

    #[test]
    fn nvenc_encoder_av1() {
        assert_eq!(nvenc_video_encoder_for("libaom-av1"), Some("av1_nvenc"));
    }

    #[test]
    fn nvenc_encoder_unsupported() {
        assert_eq!(nvenc_video_encoder_for("libvpx-vp9"), None);
    }

    #[test]
    fn hardware_encoder_for_returns_name_and_device_flags_for_nvenc() {
        let (name, input_flags, flags) =
            hardware_encoder_for("libx264", Mechanism::Nvenc, 2).unwrap();
        assert_eq!(name, "h264_nvenc");
        assert!(input_flags.is_empty());
        assert_eq!(flags, vec!["-gpu".to_string(), "2".to_string()]);
    }

    #[test]
    fn hardware_encoder_for_vaapi_uploads_and_init_device() {
        let (name, input_flags, flags) =
            hardware_encoder_for("libx264", Mechanism::Vaapi, 3).unwrap();
        assert_eq!(name, "h264_vaapi");
        assert_eq!(
            input_flags,
            vec![
                "-vaapi_device".to_string(),
                mariner_media::hardware::vaapi_device(3)
            ]
        );
        assert_eq!(
            flags,
            vec!["-vf".to_string(), "format=nv12,hwupload".to_string()]
        );
    }

    #[test]
    fn software_mechanism_has_no_hardware_encoder() {
        assert!(hardware_encoder_for("libx264", Mechanism::None, 0).is_none());
        assert!(hardware_encoder_for("libx264", Mechanism::Qsv, 0).is_none());
    }

    #[test]
    fn v4l2_m2m_encoder_h264() {
        assert_eq!(v4l2_m2m_video_encoder_for("libx264"), Some("h264_v4l2m2m"));
        assert_eq!(v4l2_m2m_video_encoder_for("libx265"), None);
    }

    #[test]
    fn hardware_encoder_for_v4l2_m2m_cpu_frames_no_device_flags() {
        let (name, input_flags, flags) =
            hardware_encoder_for("libx264", Mechanism::V4L2M2M, 1).unwrap();
        assert_eq!(name, "h264_v4l2m2m");
        assert!(input_flags.is_empty());
        assert!(flags.is_empty());
    }

    /// A runner that records how many times it was called and returns a
    /// pre-configured result.
    #[derive(Clone)]
    struct RecordingRunner {
        calls: Arc<std::sync::atomic::AtomicUsize>,
        last_flags: Arc<std::sync::Mutex<Vec<String>>>,
        last_encoder: Arc<std::sync::Mutex<String>>,
        result: Result<(), TranscodeError>,
    }

    impl RecordingRunner {
        fn new_success() -> Self {
            Self {
                calls: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
                last_flags: Arc::new(std::sync::Mutex::new(Vec::new())),
                last_encoder: Arc::new(std::sync::Mutex::new(String::new())),
                result: Ok(()),
            }
        }

        fn new_failure() -> Self {
            Self {
                calls: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
                last_flags: Arc::new(std::sync::Mutex::new(Vec::new())),
                last_encoder: Arc::new(std::sync::Mutex::new(String::new())),
                result: Err(TranscodeError::SpawnError("simulated failure".into())),
            }
        }

        fn call_count(&self) -> usize {
            self.calls.load(std::sync::atomic::Ordering::SeqCst)
        }

        fn flags(&self) -> Vec<String> {
            self.last_flags.lock().expect("flags lock").clone()
        }

        fn encoder(&self) -> String {
            self.last_encoder.lock().expect("encoder lock").clone()
        }
    }

    #[async_trait]
    impl TranscodeRunner for RecordingRunner {
        async fn run(
            &self,
            _input: &Path,
            _pre_input_flags: &[&str],
            _video_encoder: &str,
            _audio_encoder: &str,
            _container_format: &str,
            _extra_flags: &[&str],
            _start_seconds: f64,
        ) -> Result<TranscodeSession, TranscodeError> {
            *self.last_flags.lock().expect("flags lock") =
                _extra_flags.iter().map(|s| (*s).to_owned()).collect();
            *self.last_encoder.lock().expect("encoder lock") = _video_encoder.to_owned();
            self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            match &self.result {
                Ok(()) => {
                    // Use cat on a known file to create a valid session.
                    let child = tokio::process::Command::new("cat")
                        .arg("/dev/null")
                        .stdin(std::process::Stdio::null())
                        .stdout(std::process::Stdio::piped())
                        .stderr(std::process::Stdio::piped())
                        .kill_on_drop(true)
                        .spawn()
                        .map_err(|e| TranscodeError::SpawnError(e.to_string()))?;
                    Ok(TranscodeSession::from_child(child))
                }
                Err(e) => Err(e.clone()),
            }
        }
    }

    #[tokio::test]
    async fn nvenc_available_routes_to_hardware() {
        let sw = Arc::new(RecordingRunner::new_success());
        let hw = Arc::new(RecordingRunner::new_success());
        let service = TranscodeService::with_hardware(sw.clone(), hw.clone(), Mechanism::Nvenc, 0);

        let result = service
            .start_transcode(
                Path::new("/dev/null"),
                &TranscodeProfile {
                    container: "mp4".into(),
                    video_codec: Some("h264".into()),
                    audio_codec: Some("aac".into()),
                },
                0.0,
                None,
            )
            .await;

        assert!(result.is_ok(), "transcode should succeed");
        assert_eq!(hw.call_count(), 1, "hardware runner should be called once");
        assert_eq!(sw.call_count(), 0, "software runner should not be called");
    }

    #[tokio::test]
    async fn vaapi_routes_to_hardware_with_upload_graph() {
        // Any configured mechanism routes to the hardware runner here.
        let sw = Arc::new(RecordingRunner::new_success());
        let hw = Arc::new(RecordingRunner::new_success());
        let service = TranscodeService::with_hardware(sw.clone(), hw.clone(), Mechanism::Vaapi, 0);

        let result = service
            .start_transcode(
                Path::new("/dev/null"),
                &TranscodeProfile {
                    container: "mp4".into(),
                    video_codec: Some("h264".into()),
                    audio_codec: Some("aac".into()),
                },
                0.0,
                None,
            )
            .await;

        assert!(result.is_ok(), "transcode should succeed");
        assert_eq!(hw.call_count(), 1, "hardware runner should be called");
        assert_eq!(sw.call_count(), 0, "software runner should not be called");
    }

    #[tokio::test]
    async fn nvenc_unavailable_routes_to_software() {
        let sw = Arc::new(RecordingRunner::new_success());
        let service = TranscodeService::new(sw.clone());

        let result = service
            .start_transcode(
                Path::new("/dev/null"),
                &TranscodeProfile {
                    container: "mp4".into(),
                    video_codec: Some("h264".into()),
                    audio_codec: Some("aac".into()),
                },
                0.0,
                None,
            )
            .await;

        assert!(result.is_ok(), "transcode should succeed");
        assert_eq!(sw.call_count(), 1, "software runner should be called");
    }

    #[tokio::test]
    async fn nvenc_runtime_failure_falls_back_to_software() {
        let sw = Arc::new(RecordingRunner::new_success());
        let hw = Arc::new(RecordingRunner::new_failure());
        let service = TranscodeService::with_hardware(sw.clone(), hw.clone(), Mechanism::Nvenc, 0);

        let result = service
            .start_transcode(
                Path::new("/dev/null"),
                &TranscodeProfile {
                    container: "mp4".into(),
                    video_codec: Some("h264".into()),
                    audio_codec: Some("aac".into()),
                },
                0.0,
                None,
            )
            .await;

        assert!(result.is_ok(), "transcode should succeed");
        assert_eq!(hw.call_count(), 1, "hardware runner should be called once");
        assert_eq!(
            sw.call_count(),
            1,
            "software runner should be called as fallback"
        );
    }

    #[tokio::test]
    async fn vp9_is_rejected_before_any_runner() {
        let sw = Arc::new(RecordingRunner::new_success());
        let hw = Arc::new(RecordingRunner::new_success());
        let service = TranscodeService::with_hardware(sw.clone(), hw.clone(), Mechanism::Nvenc, 0);

        let result = service
            .start_transcode(
                Path::new("/dev/null"),
                &TranscodeProfile {
                    container: "webm".into(),
                    video_codec: Some("vp9".into()),
                    audio_codec: Some("opus".into()),
                },
                0.0,
                None,
            )
            .await;

        assert!(
            matches!(result, Err(TranscodeServiceError::UnsupportedTarget(_))),
            "vp9 must be rejected: the artifact has no libvpx"
        );
        assert_eq!(hw.call_count(), 0, "no hardware spawn");
        assert_eq!(sw.call_count(), 0, "no software spawn");
    }

    #[test]
    fn direct_video_encoder_rejects_codecs_the_artifact_cannot_encode() {
        assert_eq!(direct_video_encoder("h264").expect("h264"), "libx264");
        assert_eq!(direct_video_encoder("hevc").expect("hevc"), "libx265");
        assert_eq!(direct_video_encoder("av1").expect("av1"), "libaom-av1");

        for codec in ["vp8", "vp9", "prores"] {
            assert!(
                matches!(
                    direct_video_encoder(codec),
                    Err(TranscodeServiceError::UnsupportedTarget(_))
                ),
                "{codec} must be rejected before spawning ffmpeg"
            );
        }
    }

    /// R1: once shutdown starts, a new direct transcode is refused before the
    /// runner is reached (no child is spawned into a dying process).
    #[tokio::test]
    async fn transcode_refuses_new_work_once_shutdown_began() {
        let runner = Arc::new(RecordingRunner::new_success());
        let coordinator = crate::shutdown::ShutdownCoordinator::new();
        coordinator
            .shutdown(std::time::Duration::from_millis(10))
            .await;
        let service = TranscodeService::new(runner.clone()).with_shutdown(coordinator);

        let result = service
            .start_transcode(
                Path::new("/media/movie.mkv"),
                &TranscodeProfile {
                    container: "mp4".into(),
                    video_codec: Some("h264".into()),
                    audio_codec: Some("aac".into()),
                },
                0.0,
                None,
            )
            .await;

        assert!(matches!(
            result,
            Err(TranscodeServiceError::Runner(TranscodeError::Cancelled))
        ));
        assert_eq!(runner.call_count(), 0, "no child may be spawned");
    }
    #[cfg(unix)]
    fn write_fake_executable(dir: &Path, name: &str, body: &str) -> std::path::PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join(name);
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).expect("write script");
        let mut perms = std::fs::metadata(&path)
            .expect("script metadata")
            .permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&path, perms).expect("chmod script");
        path
    }

    fn default_profile() -> TranscodeProfile {
        TranscodeProfile {
            container: "mp4".into(),
            video_codec: Some("h264".into()),
            audio_codec: Some("aac".into()),
        }
    }

    #[tokio::test]
    async fn lease_holds_permit_until_dropped_and_caps_with_bounded_busy() {
        let sw = Arc::new(RecordingRunner::new_success());
        let service = TranscodeService::new(sw.clone()).with_streaming_limits(
            1,
            std::time::Duration::from_millis(100),
            std::time::Duration::from_secs(1),
            std::time::Duration::from_secs(300),
        );
        let first = service
            .start_transcode(Path::new("/dev/null"), &default_profile(), 0.0, None)
            .await
            .expect("first lease");
        assert_eq!(sw.call_count(), 1);

        let started = std::time::Instant::now();
        let err = service
            .start_transcode(Path::new("/dev/null"), &default_profile(), 0.0, None)
            .await
            .expect_err("cap must reject while lease is held");
        assert!(matches!(err, TranscodeServiceError::Busy));
        assert!(started.elapsed() >= std::time::Duration::from_millis(80));
        assert!(started.elapsed() < std::time::Duration::from_secs(2));
        assert_eq!(sw.call_count(), 1, "a busy request must not spawn a child");

        drop(first);
        let second = service
            .start_transcode(Path::new("/dev/null"), &default_profile(), 0.0, None)
            .await
            .expect("permit released with lease drop");
        assert_eq!(sw.call_count(), 2);
        drop(second);
    }

    #[tokio::test]
    async fn unsupported_target_is_rejected_before_waiting_for_a_slot() {
        let sw = Arc::new(RecordingRunner::new_success());
        let service = TranscodeService::new(sw.clone()).with_streaming_limits(
            1,
            std::time::Duration::from_millis(1),
            std::time::Duration::from_secs(1),
            std::time::Duration::from_secs(300),
        );
        let held = service
            .start_transcode(Path::new("/dev/null"), &default_profile(), 0.0, None)
            .await
            .expect("first lease");
        let bad = TranscodeProfile {
            container: "avi".into(),
            video_codec: Some("h264".into()),
            audio_codec: Some("aac".into()),
        };
        let err = service
            .start_transcode(Path::new("/dev/null"), &bad, 0.0, None)
            .await
            .expect_err("unsupported container");
        assert!(matches!(err, TranscodeServiceError::UnsupportedTarget(_)));
        assert_eq!(sw.call_count(), 1);
        drop(held);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn startup_stall_returns_stalled_with_stderr_before_headers() {
        let dir = tempfile::tempdir().expect("tempdir");
        let script = write_fake_executable(
            dir.path(),
            "hang-startup",
            "echo 'startup-boom' >&2\nexec sleep 300",
        );
        let runner = mariner_media::transcode::FfmpegRunner::with_executable(
            script.to_string_lossy().to_string(),
        );
        let service = TranscodeService::new(Arc::new(runner)).with_streaming_limits(
            1,
            std::time::Duration::from_secs(1),
            std::time::Duration::from_millis(150),
            std::time::Duration::from_secs(300),
        );
        let lease = service
            .start_transcode(Path::new("/dev/null"), &default_profile(), 0.0, None)
            .await
            .expect("spawn");
        let pid = lease.pid().expect("pid");
        let err = lease
            .start_stream()
            .await
            .expect_err("startup must time out");
        match err {
            TranscodeServiceError::Runner(TranscodeError::Stalled { stderr }) => {
                assert!(
                    stderr.contains("startup-boom"),
                    "stalled startup must surface bounded stderr, got: {stderr:?}"
                );
            }
            other => panic!("expected Stalled, got {other:?}"),
        }
        #[cfg(target_os = "linux")]
        {
            let mut gone = false;
            for _ in 0..100 {
                if !Path::new(&format!("/proc/{pid}")).exists() {
                    gone = true;
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
            assert!(gone, "stalled startup child must be reaped");
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn startup_eof_without_exit_is_bounded_and_reaped() {
        let dir = tempfile::tempdir().expect("tempdir");
        let script = write_fake_executable(
            dir.path(),
            "eof-hang",
            "echo 'eof-hang' >&2; exec 1>&-; exec sleep 300",
        );
        let runner = mariner_media::transcode::FfmpegRunner::with_executable(
            script.to_string_lossy().to_string(),
        );
        let service = TranscodeService::new(Arc::new(runner)).with_streaming_limits(
            1,
            std::time::Duration::from_secs(1),
            std::time::Duration::from_millis(150),
            std::time::Duration::from_secs(300),
        );
        let lease = service
            .start_transcode(Path::new("/dev/null"), &default_profile(), 0.0, None)
            .await
            .expect("spawn");
        let pid = lease.pid().expect("pid");
        let started = std::time::Instant::now();
        let err = tokio::time::timeout(std::time::Duration::from_secs(3), lease.start_stream())
            .await
            .expect("startup EOF wait must be bounded")
            .expect_err("a child that closed stdout without exiting must be stopped");
        assert!(
            started.elapsed() < std::time::Duration::from_secs(2),
            "startup EOF path must respect the startup deadline"
        );
        match err {
            TranscodeServiceError::Runner(TranscodeError::Stalled { stderr }) => {
                assert!(
                    stderr.contains("eof-hang"),
                    "bounded stderr must survive the early EOF stop, got: {stderr:?}"
                );
            }
            other => panic!("expected Stalled, got {other:?}"),
        }
        #[cfg(target_os = "linux")]
        {
            let mut gone = false;
            for _ in 0..100 {
                if !Path::new(&format!("/proc/{pid}")).exists() {
                    gone = true;
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
            assert!(gone, "early-EOF child must be reaped");
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn dropping_stream_after_stdout_eof_releases_the_permit() {
        let dir = tempfile::tempdir().expect("tempdir");
        let script = write_fake_executable(
            dir.path(),
            "first-then-eof-hang",
            "printf 'first'; exec 1>&-; exec sleep 300",
        );
        let runner = mariner_media::transcode::FfmpegRunner::with_executable(
            script.to_string_lossy().to_string(),
        );
        let service = TranscodeService::new(Arc::new(runner)).with_streaming_limits(
            1,
            std::time::Duration::from_millis(500),
            std::time::Duration::from_secs(1),
            std::time::Duration::from_secs(300),
        );
        let lease = service
            .start_transcode(Path::new("/dev/null"), &default_profile(), 0.0, None)
            .await
            .expect("spawn");
        let mut stream = lease.start_stream().await.expect("first chunk ready");
        use futures_util::StreamExt as _;
        let first = stream
            .next()
            .await
            .expect("first chunk item")
            .expect("first chunk ok");
        assert_eq!(first, b"first");

        drop(stream);
        let second = tokio::time::timeout(
            std::time::Duration::from_secs(2),
            service.start_transcode(Path::new("/dev/null"), &default_profile(), 0.0, None),
        )
        .await
        .expect("dropping the stream must release the permit")
        .expect("second transcode slot");
        drop(second);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn stall_watchdog_reaps_a_hung_child_and_errors_the_stream() {
        let dir = tempfile::tempdir().expect("tempdir");
        let script = write_fake_executable(
            dir.path(),
            "hang-midstream",
            "printf 'first'; echo 'mid-boom' >&2; exec sleep 300",
        );
        let runner = mariner_media::transcode::FfmpegRunner::with_executable(
            script.to_string_lossy().to_string(),
        );
        let service = TranscodeService::new(Arc::new(runner)).with_streaming_limits(
            1,
            std::time::Duration::from_secs(1),
            std::time::Duration::from_secs(1),
            std::time::Duration::from_millis(250),
        );
        let lease = service
            .start_transcode(Path::new("/dev/null"), &default_profile(), 0.0, None)
            .await
            .expect("spawn");
        let pid = lease.pid().expect("pid");
        let mut stream = lease.start_stream().await.expect("first chunk ready");
        use futures_util::StreamExt as _;
        let first = stream
            .next()
            .await
            .expect("first chunk item")
            .expect("first chunk ok");
        assert_eq!(first, b"first");
        let failure = tokio::time::timeout(std::time::Duration::from_secs(5), stream.next())
            .await
            .expect("watchdog must fire")
            .expect("stream must yield an error item");
        assert!(failure.is_err(), "stalled stream must end with an error");
        #[cfg(target_os = "linux")]
        {
            let mut gone = false;
            for _ in 0..100 {
                if !Path::new(&format!("/proc/{pid}")).exists() {
                    gone = true;
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
            assert!(gone, "stalled child must be reaped");
        }
    }

    fn hdr_tech() -> MediaTechnicalInfo {
        MediaTechnicalInfo {
            id: crate::MediaTechnicalInfoId::new(),
            media_item_id: crate::ItemId::new(),
            container: Some("matroska".into()),
            video_codec: Some("hevc".into()),
            video_profile: Some("Main 10".into()),
            video_pix_fmt: Some("yuv420p10le".into()),
            color_transfer: Some("smpte2084".into()),
            color_primaries: Some("bt2020".into()),
            color_space: Some("bt2020nc".into()),
            color_range: Some("tv".into()),
            mastering_display: None,
            max_content_light_level: None,
            max_frame_average_light_level: None,
            dolby_vision_profile: None,
            dolby_vision_level: None,
            audio_codec: Some("aac".into()),
            audio_channels: Some(2),
            audio_sample_rate: Some(48000),
            resolution_width: Some(3840),
            resolution_height: Some(2160),
            video_frame_rate: Some(24.0),
            duration_seconds: Some(120.0),
            created_at: 1,
            updated_at: 1,
        }
    }

    #[tokio::test]
    async fn hdr_request_routes_to_hardware_10bit_with_color_tags() {
        let sw = Arc::new(RecordingRunner::new_success());
        let hw = Arc::new(RecordingRunner::new_success());
        let service = TranscodeService::with_hardware(sw.clone(), hw.clone(), Mechanism::Vaapi, 0)
            .with_tonemap(true, true, vec![OutputCodec::Hevc]);
        let profile = TranscodeProfile {
            container: "mp4".into(),
            video_codec: Some("hevc".into()),
            audio_codec: Some("aac".into()),
        };
        let lease = service
            .start_transcode_with_color(
                Path::new("/dev/null"),
                &profile,
                0.0,
                Some(2),
                Some(&hdr_tech()),
                true,
            )
            .await
            .expect("transcode");
        assert_eq!(lease.delivered_mode(), "hdr10");
        assert_eq!(hw.encoder(), "hevc_vaapi");
        let flags = hw.flags();
        assert!(flags.windows(2).any(|p| p == ["-color_trc", "smpte2084"]));
        assert!(
            flags
                .windows(2)
                .any(|p| p == ["-vf", "format=p010le,hwupload"])
        );
    }

    #[tokio::test]
    async fn hdr_source_defaults_to_tone_mapped_sdr_on_software_path() {
        let sw = Arc::new(RecordingRunner::new_success());
        let service = TranscodeService::new(sw.clone()).with_tonemap(true, true, vec![]);
        let profile = TranscodeProfile {
            container: "mp4".into(),
            video_codec: Some("h264".into()),
            audio_codec: Some("aac".into()),
        };
        let lease = service
            .start_transcode_with_color(
                Path::new("/dev/null"),
                &profile,
                0.0,
                Some(2),
                Some(&hdr_tech()),
                false,
            )
            .await
            .expect("transcode");
        assert_eq!(lease.delivered_mode(), "sdr_tone_mapped");
        let flags = sw.flags();
        assert!(flags.windows(2).any(|p| p == ["-color_trc", "bt709"]));
        let vf = flags.windows(2).find(|p| p[0] == "-vf").expect("-vf");
        assert!(vf[1].contains("zscale=t=linear:npl=100"));
        assert!(vf[1].contains("tonemap=tonemap=hable"));
    }

    #[tokio::test]
    async fn missing_tonemap_filters_fail_hdr_tone_map_explicitly() {
        let sw = Arc::new(RecordingRunner::new_success());
        let service = TranscodeService::new(sw).with_tonemap(true, false, vec![]);
        let profile = TranscodeProfile {
            container: "mp4".into(),
            video_codec: Some("h264".into()),
            audio_codec: Some("aac".into()),
        };
        let err = service
            .start_transcode_with_color(
                Path::new("/dev/null"),
                &profile,
                0.0,
                None,
                Some(&hdr_tech()),
                false,
            )
            .await
            .expect_err("missing filters must fail");
        assert!(matches!(err, TranscodeServiceError::TonemapUnavailable(_)));
    }
}
