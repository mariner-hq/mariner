//! HLS adaptive-bitrate streaming — segment generation + manifest layer.
//!
//! Builds on the transcoding encoder mappings but replaces the stdout-pipe
//! ffmpeg invocation with a segmented HLS output that writes `.m3u8` and `.ts`
//! files to disk, so clients can adapt quality to available bandwidth.
//!
//! # Rendition ladder (fixed, v1)
//!
//! Three quality tiers, capped at source resolution (no upscaling):
//!
//! | Tier | Resolution | Video bitrate |
//! |-------|------------|---------------|
//! | 1080p | 1920×1080 | 5000 kbps |
//! | 720p | 1280×720 | 2800 kbps |
//! | 480p | 854×480 | 1400 kbps |
//!
//! # Session layout
//!
//! ```text
//! {cache_dir}/{session_uuid}/
//!   master.m3u8          ← written once the first segment lands (clients poll until it appears)
//!   1080p/
//!     playlist.m3u8      ← ffmpeg variant playlist
//!     segment_000.ts
//!    ...
//!   720p/ ...
//!   480p/ ...
//! ```
//!
//! # Host dependency
//!
//! Requires ffmpeg on `PATH`. The executable is resolved at runtime (not at
//! compile time) — same pattern as `crate::transcode` and `crate::probe`.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use thiserror::Error;
use tracing;

// ---------------------------------------------------------------------------
// Rendition ladder
// ---------------------------------------------------------------------------

/// A single quality tier in the fixed rendition ladder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenditionTier {
    /// Human-readable label, e.g. `"1080p"`.
    pub name: &'static str,
    /// Target width in pixels.
    pub width: u32,
    /// Target height in pixels.
    pub height: u32,
    /// Target video bitrate in kbps.
    pub video_bitrate_kbps: u32,
    /// Target average bandwidth in bps (for the `#EXT-X-STREAM-INF` tag).
    pub bandwidth: u32,
}

/// Fixed rendition ladder for v1: three tiers (1080p, 720p, 480p).
///
/// Audio bitrate is fixed at 128 kbps for all tiers (AAC).
pub const RENDITION_LADDER: &[RenditionTier] = &[
    RenditionTier {
        name: "1080p",
        width: 1920,
        height: 1080,
        video_bitrate_kbps: 5000,
        // video + audio + ~10% overhead
        bandwidth: 5_800_000,
    },
    RenditionTier {
        name: "720p",
        width: 1280,
        height: 720,
        video_bitrate_kbps: 2800,
        bandwidth: 3_300_000,
    },
    RenditionTier {
        name: "480p",
        width: 854,
        height: 480,
        video_bitrate_kbps: 1400,
        bandwidth: 1_700_000,
    },
];

/// Filter the rendition ladder to tiers that don't exceed the source
/// resolution (no upscaling). Returns the active tiers in order.
pub fn active_tiers(source_height: u32) -> Vec<&'static RenditionTier> {
    RENDITION_LADDER
        .iter()
        .filter(|t| t.height <= source_height)
        .collect()
}

/// A passthrough rendition at the source's own resolution — used when the
/// source is below the ladder floor (Issue 10: a 720×404 FLV has no
/// downscale tier, but must still stream). The scale filter at source dims is
/// a no-op; dims are rounded down to even for `yuv420p`/`nv12` (the
/// encoder formats). Bitrate scales with pixel area relative to the 480p rung,
/// clamped to a sane range.
pub fn source_tier(width: u32, height: u32) -> RenditionTier {
    let w = width.max(2) - (width.max(2) % 2);
    let h = height.max(2) - (height.max(2) % 2);
    let area = (w * h) as f64;
    let bitrate = ((1400.0 * (area / (854.0 * 480.0))).round() as u32).clamp(400, 1400);
    RenditionTier {
        name: "source",
        width: w,
        height: h,
        video_bitrate_kbps: bitrate,
        // video + audio + ~10% overhead (mirrors the ladder's bandwidth math)
        bandwidth: bitrate * 1000 + 250_000,
    }
}

/// Resolve the ladder for a source: the downscale tiers that fit, or — when
/// the source is below the ladder floor (SD content) — a single passthrough
/// tier at the source's own resolution so the session always has at least one
/// rung. An unknown source height (no tech info) yields an empty set.
pub fn resolve_tiers(source_width: u32, source_height: u32) -> Vec<RenditionTier> {
    let mut tiers: Vec<RenditionTier> = active_tiers(source_height).into_iter().cloned().collect();
    if tiers.is_empty() && source_height > 0 {
        tiers.push(source_tier(source_width, source_height));
    }
    tiers
}

// ---------------------------------------------------------------------------
// Session handle
// ---------------------------------------------------------------------------

/// A running HLS transcode process.
///
/// The child process is killed when the handle is dropped — same lifetime
/// contract as [`crate::transcode::TranscodeSession`].
pub struct HlsTranscodeHandle {
    child: tokio::process::Child,
    /// The session directory (used by cleanup to kill + remove).
    session_dir: PathBuf,
    /// The retained tail of ffmpeg's stderr plus a completion flag — written
    /// by the drain task spawned in [`start_hls_transcode`].
    stderr: Arc<tokio::sync::Mutex<StderrCapture>>,
    /// True once `wait`/`try_wait` observed the process exit. The child
    /// was reaped, so `drop` must not `start_kill` it — that errors and logs
    /// a spurious warning on every naturally-completed transcode.
    reaped: bool,
}

/// Bounded stderr retention: enough to show the failure reason, small enough
/// that a verbose long transcode can't accumulate unbounded memory.
const STDERR_TAIL_CAP: usize = 8 * 1024;

/// Shared stderr capture state — `done` flips once the pipe hits EOF, so
/// callers can wait for the final failure text deterministically.
#[derive(Default)]
struct StderrCapture {
    tail: String,
    done: bool,
}

impl std::fmt::Debug for HlsTranscodeHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HlsTranscodeHandle")
            .field("child_id", &self.child.id())
            .field("session_dir", &self.session_dir)
            .finish()
    }
}

impl HlsTranscodeHandle {
    /// Wait for the transcode to finish and return its exit status.
    pub async fn wait(&mut self) -> std::io::Result<std::process::ExitStatus> {
        let status = self.child.wait().await;
        self.reaped = true;
        status
    }

    /// Stop the transcode on session teardown: `SIGTERM`, then a bounded
    /// `SIGKILL`, and reap the child. Returns the stop outcome so shutdown can
    /// log an unkillable (`D`-state) child instead of pretending it was
    /// reaped.
    ///
    /// Idempotent with [`Drop`]: a reaped child is not signalled again, and a
    /// child already stopped here is flagged so `Drop` is a no-op.
    pub async fn terminate(
        &mut self,
        policy: crate::process::StopPolicy,
    ) -> crate::process::ChildStop {
        let outcome = crate::process::stop_child(&mut self.child, policy).await;
        // `stop_child` reaps on every non-`Unreaped` path. Mark the handle so
        // `Drop` does not `start_kill` a pid that is already gone (which would
        // log a spurious warning on every teardown).
        if outcome.is_reaped() {
            self.reaped = true;
        }
        outcome
    }

    /// Non-blocking exit check — `Some(status)` once the process has exited.
    pub fn try_wait(&mut self) -> std::io::Result<Option<std::process::ExitStatus>> {
        let status = self.child.try_wait();
        if matches!(status, Ok(Some(_))) {
            self.reaped = true;
        }
        status
    }

    /// The session directory where segments and playlists are written.
    pub fn session_dir(&self) -> &Path {
        &self.session_dir
    }

    /// The transcode process's OS pid — the pause watchdog suspends and
    /// resumes the process by this pid (Fix A / WI-2).
    pub fn pid(&self) -> Option<u32> {
        self.child.id()
    }

    /// The stderr tail captured so far (empty while the process runs).
    pub async fn stderr_tail(&self) -> String {
        self.stderr.lock().await.tail.clone()
    }

    /// The stderr tail once the drain has reached EOF, bounded by `timeout` —
    /// a just-exited process flushes its pipe immediately, but the drain task
    /// may not have been scheduled yet, so callers that need the failure text
    /// wait for it deterministically instead of racing it.
    pub async fn stderr_tail_settled(&self, timeout: Duration) -> String {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            {
                let capture = self.stderr.lock().await;
                if capture.done || tokio::time::Instant::now() >= deadline {
                    return capture.tail.clone();
                }
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }
}

impl Drop for HlsTranscodeHandle {
    fn drop(&mut self) {
        // A reaped child is already gone — `start_kill` would error and log a
        // spurious warning on every naturally-completed transcode (the
        // success path awaited `wait`, which reaped it).
        if self.reaped {
            return;
        }
        if let Err(e) = self.child.start_kill() {
            tracing::warn!(
                child_id = self.child.id(),
                error = %e,
                "failed to kill HLS transcode process on drop"
            );
        }
    }
}

// ---------------------------------------------------------------------------
// Error type
// ---------------------------------------------------------------------------

/// Errors from the HLS transcoding layer.
#[derive(Error, Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum HlsError {
    /// ffmpeg was not found on `PATH`.
    #[error("ffmpeg not found on PATH")]
    FfmpegNotFound,

    /// The ffmpeg process could not be spawned.
    #[error("failed to spawn ffmpeg: {0}")]
    SpawnError(String),

    /// The source has no video stream (required for HLS — audio-only not supported in v1).
    #[error("source has no video stream; audio-only HLS is not supported in v1")]
    NoVideoStream,

    /// Filesystem I/O error.
    #[error("I/O error: {0}")]
    IoError(String),

    /// The source resolution couldn't be determined (needed for tier capping).
    #[error("cannot determine source resolution")]
    UnknownResolution,
}

// ---------------------------------------------------------------------------
// ffmpeg HLS command construction
// ---------------------------------------------------------------------------

/// The x264/x265 preset used for software HLS encoding: fast enough to emit
/// the first segment in a couple of seconds on a mid-range CPU while three
/// rungs share one encode pass. libaom-av1 has no `-preset` vocabulary — its
/// speed knob is `-cpu-used` (8 = fastest). Hardware encoders (NVENC/VAAPI)
/// keep their defaults.
const SOFTWARE_ENCODE_PRESET: &str = "veryfast";
/// libaom-av1's fastest `-cpu-used` setting — the software-AV1 analogue of
/// `veryfast`, keeping the first segment within reach on software AV1 boxes.
const AV1_CPU_USED: &str = "8";

/// Extra per-stream encoder flags for the HLS ladder (WI-7). Software x264/
/// x265 get a fast preset, software AV1 gets `-cpu-used 8` (verified against
/// ffmpeg 8/9: libx265 accepts the x264 preset + GOP flags; libaom-av1
/// accepts `-g` and `-cpu-used` but not `-preset`). Hardware encoders use
/// their own preset vocabulary and keep their defaults.
fn encoder_preset_args(video_encoder: &str) -> &'static [&'static str] {
    match video_encoder {
        "libx264" | "libx265" => &["-preset:v", SOFTWARE_ENCODE_PRESET],
        "libaom-av1" => &["-cpu-used:v", AV1_CPU_USED],
        _ => &[],
    }
}

/// Build and spawn an ffmpeg process that produces HLS segmented output.
///
/// # Arguments
/// How the HLS ladder handles audio.
///
/// The default re-encodes every variant's audio (AAC — the wide-compatibility
/// choice for HLS). Passthrough stream-copies the source's primary audio
/// bitstream into every variant (`-c:a copy`) — preserving 5.1 ac3/eac3
/// instead of downconverting to 128k AAC stereo — for codecs the TS muxer and
/// browsers can carry. Verified on ffmpeg 8/9: per-variant copy of the SAME
/// input stream is accepted by the HLS muxer and the auto-generated master
/// playlist's `CODECS` attribute reflects the real audio codec (hls.js uses
/// it for capability filtering).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HlsAudioMode {
    /// Re-encode every variant's audio with the given ffmpeg encoder name
    /// (e.g. `"aac"`) at 128k.
    Reencode(&'static str),
    /// Stream-copy the source's primary audio into every variant (`-c:a copy`).
    Passthrough,
}

/// Resolve how the HLS ladder handles audio for a source: passthrough when
/// the source's primary audio codec is in the configured whitelist (ac3/eac3
/// by default), otherwise the standard AAC re-encode. Unprobed sources and
/// non-whitelisted codecs (dts, truehd, …) stay AAC — the TS muxer can't
/// carry them, and browsers don't play them in MSE.
pub fn audio_mode_for(
    source_audio_codec: Option<&str>,
    passthrough_codecs: &[impl AsRef<str>],
    default_encoder: &'static str,
) -> HlsAudioMode {
    match source_audio_codec {
        Some(codec)
            if passthrough_codecs
                .iter()
                .any(|c| c.as_ref().eq_ignore_ascii_case(codec)) =>
        {
            HlsAudioMode::Passthrough
        }
        _ => HlsAudioMode::Reencode(default_encoder),
    }
}

/// Whether a source video codec can feed the full-GPU VAAPI ladder
/// (Issue 19). `scale_vaapi` consumes hardware surfaces, so the source must
/// be VAAPI-decodable; mpeg4 ASP (`No support for codec mpeg4 profile 15` on
/// AMD drivers) can't be — its session must start on the CPU chain instead of
/// paying a guaranteed startup failure + fallback on every play.
/// Codec names are ffprobe's `codec_name` values.
///
/// This is the static MECHANISM-level set. The service additionally gates
/// AV1 on the boot per-codec decode probe (`HlsService::with_av1_gpu_ladder`,
/// Issue 19 follow-up): a device that can't surface-decode AV1 (VCN-2) keeps
/// AV1 out of the GPU ladder even though the mechanism nominally supports it.
pub fn vaapi_decodable_codec(codec: Option<&str>) -> bool {
    matches!(
        codec.map(str::to_ascii_lowercase).as_deref(),
        Some("h264" | "hevc" | "vp9" | "av1" | "mpeg2video" | "vc1")
    )
}

/// Resolve the effective ladder encoder for a source codec (Issue 19 +
/// follow-up, refined 2026-08-30). Two gates:
/// - The full-GPU ladder (`scale_vaapi`) only for VAAPI-decodable codecs, and
///   AV1 only when the boot per-codec probe proved the device hw-decodes it —
///   otherwise the CPU chain (no ladder-attempt + fallback penalty).
/// - AV1 on a device that can't hw-decode it must ALSO drop decode hwaccel:
///   the CPU chain's `-hwaccel vaapi` auto-download decode does NOT fall back
///   to dav1d — ffmpeg's vaapi AV1 decoder fails to init ("No support for
///   codec av1 profile 0") and the session dies with zero frames (the master
///   playlist never appears). Pure dav1d decode + the hardware encoder (via
///   the graph's hwupload) is the surviving shape.
///
/// Pure — extracted for unit tests.
pub fn resolve_session_encoder(
    encoder: crate::hardware::LadderEncoder,
    codec: Option<&str>,
    av1_gpu_ladder: bool,
) -> crate::hardware::LadderEncoder {
    let mut encoder = encoder;
    if encoder.uses_gpu_ladder() {
        let codec_ok = match codec {
            Some(c) if c.eq_ignore_ascii_case("av1") => av1_gpu_ladder,
            _ => true,
        };
        if !codec_ok || !vaapi_decodable_codec(codec) {
            encoder = encoder.without_gpu_ladder();
        }
    }
    if encoder.hw_decode_enabled()
        && codec.is_some_and(|c| c.eq_ignore_ascii_case("av1"))
        && !av1_gpu_ladder
    {
        encoder = encoder.with_hw_decode(false);
    }
    encoder
}

/// The ladder fallback chain for a session: the CPU-chain variant of the
/// ladder encoder (when it uses the GPU ladder), then pure software.
///
/// AV1's CPU-chain variant drops decode hwaccel (Issue 19 follow-up,
/// test-drive 6): the boot probe's synthetic clip surface-decodes even on
/// VCN-2, but REAL AV1 files are refused by the vaapi decoder ("No support
/// for codec av1 profile 0") — so the CPU chain must decode in software
/// (dav1d), or it dies too and the session limps to pure software (libx264,
/// losing the hardware ENCODER as well).
///
/// Pure — extracted for unit tests.
pub fn session_fallbacks(
    encoder: &crate::hardware::LadderEncoder,
    codec: Option<&str>,
    sw_video_enc: &str,
) -> Vec<crate::hardware::LadderEncoder> {
    let sw_encoder = crate::hardware::LadderEncoder::software();
    let mut fallbacks = Vec::new();
    if encoder.uses_gpu_ladder() {
        let mut cpu_chain = encoder.without_gpu_ladder();
        if codec.is_some_and(|c| c.eq_ignore_ascii_case("av1")) {
            cpu_chain = cpu_chain.with_hw_decode(false);
        }
        fallbacks.push(cpu_chain);
    }
    if encoder.name != sw_video_enc {
        fallbacks.push(sw_encoder);
    }
    fallbacks
}

/// * `input` — path to the source media file.
/// * `output_dir` — session directory; tier subdirs are created inside it.
/// * `tiers` — active rendition tiers (already filtered/capped).
/// * `video_enc` — the resolved video encoder for the ladder (name + device
///   flags), e.g. `h264_nvenc` with `-gpu 0` or software `libx264` with none.
/// * `audio` — how the ladder handles audio (WI-6): AAC re-encode or
///   bitstream passthrough (`-c:a copy`).
/// * `start_seconds` — where in the source the transcode begins; a lazy
///   transcode only emits segments from this point on. `0` = from the start.
/// * `audio_channels` — the source's primary-audio channel count (from the
///   probe); the re-encode path caps it at 6 when >6 (Issue 20).
///
/// # Returns
/// A [`HlsTranscodeHandle`] wrapping the running child process.
pub async fn start_hls_transcode(
    input: &Path,
    output_dir: &Path,
    tiers: &[RenditionTier],
    video_enc: &crate::hardware::LadderEncoder,
    audio: HlsAudioMode,
    start_seconds: f64,
    audio_channels: Option<i64>,
) -> Result<HlsTranscodeHandle, HlsError> {
    if tiers.is_empty() {
        return Err(HlsError::NoVideoStream);
    }

    // Create tier subdirectories before ffmpeg starts writing into them.
    for tier in tiers {
        let tier_dir = output_dir.join(tier.name);
        tokio::fs::create_dir_all(&tier_dir).await.map_err(|e| {
            HlsError::IoError(format!(
                "failed to create tier dir {}: {e}",
                tier_dir.display()
            ))
        })?;
    }

    // Build filter_complex: split + scale each tier.
    let mut filter_parts = Vec::with_capacity(tiers.len() + 1);
    let split_labels: Vec<String> = (0..tiers.len()).map(|i| format!("v{i}")).collect();
    filter_parts.push(format!(
        "[0:v]split={}{}",
        tiers.len(),
        split_labels
            .iter()
            .map(|l| format!("[{l}]"))
            .collect::<Vec<_>>()
            .join("")
    ));
    for (i, tier) in tiers.iter().enumerate() {
        filter_parts.push(tier_filter_chain(i, tier, video_enc));
    }
    let filter_complex = filter_parts.join(";");

    let mut cmd: tokio::process::Command = build_hls_command(
        input,
        output_dir,
        tiers,
        video_enc,
        audio,
        start_seconds,
        audio_channels,
        &filter_complex,
    )
    .into();

    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let mut child = cmd.spawn().map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => HlsError::FfmpegNotFound,
        _ => HlsError::SpawnError(e.to_string()),
    })?;

    // Drain stderr into a bounded tail. The pipe must be read continuously
    // (a full pipe would block ffmpeg mid-transcode) and the tail gives the
    // failure diagnostics a real error message to log instead of silence.
    let stderr = Arc::new(tokio::sync::Mutex::new(StderrCapture::default()));
    if let Some(stderr_pipe) = child.stderr.take() {
        let capture = stderr.clone();
        tokio::spawn(async move {
            use tokio::io::AsyncReadExt;
            let mut reader = stderr_pipe;
            let mut buf = [0u8; 4096];
            let mut bytes: Vec<u8> = Vec::new();
            loop {
                match reader.read(&mut buf).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        bytes.extend_from_slice(&buf[..n]);
                        // Trim the bounded tail amortized: drain once per cap
                        // of growth instead of a front-memmove on every 4 KiB
                        // read (a ring buffer would be constant-time, but
                        // `-loglevel error` writes almost nothing in practice).
                        if bytes.len() > STDERR_TAIL_CAP * 2 {
                            bytes.drain(..bytes.len() - STDERR_TAIL_CAP);
                        }
                    }
                }
            }
            let mut capture = capture.lock().await;
            capture.tail = String::from_utf8_lossy(&bytes).into_owned();
            capture.done = true;
        });
    }

    Ok(HlsTranscodeHandle {
        child,
        session_dir: output_dir.to_path_buf(),
        stderr,
        reaped: false,
    })
}

/// Build the ffmpeg command for an HLS session without spawning it — split
/// from [`start_hls_transcode`] so tests can assert the argument vector
/// (start position, segment settings) deterministically. A `std` command so
/// the args are inspectable; [`start_hls_transcode`] converts it to a tokio
/// command for async spawning.
/// The per-tier filter chain: the full-GPU `scale_vaapi` path (Fix F) or the
/// CPU chain (scale + pad + forced 8-bit format + optional `hwupload`).
/// Extracted so the ladder shape is unit-testable without spawning ffmpeg.
fn tier_filter_chain(
    i: usize,
    tier: &RenditionTier,
    video_enc: &crate::hardware::LadderEncoder,
) -> String {
    if video_enc.uses_gpu_ladder() {
        // Fix F: keep frames on the GPU end-to-end — decode stays on the
        // surface (`-hwaccel_output_format vaapi`), `scale_vaapi` scales on
        // the fixed-function scaler, and the surface-fed encoder receives
        // VAAPI frames directly. No download → CPU scale → `hwupload`
        // round-trip. `scale_vaapi` preserves aspect ratio without padding,
        // so letterboxed sources may yield slightly non-exact dimensions —
        // accepted (the player scales).
        // `format=nv12` (Issue 19) is REQUIRED: scale_vaapi passes the decode
        // format through by default, so a 10-bit source (yuv420p10le/P010)
        // reaches h264_vaapi — which has no 10-bit encode profile — and the
        // stage dies with "No usable encoding profile found". Explicitly
        // converting in the scaler keeps every source 8-bit NV12.
        return format!(
            "[v{i}]scale_vaapi=w={w}:h={h}:force_original_aspect_ratio=decrease:format=nv12[v{i}out]",
            w = tier.width,
            h = tier.height,
        );
    }
    // Force an explicit 8-bit 4:2:0 `format` at the END of each tier's
    // filter chain. This is stronger than `-pix_fmt` on the encoder: a
    // high-bit-depth source (10-bit HEVC/H.264, HDR) survives `scale`
    // unchanged, and ffmpeg's NVENC wrapper can auto-select a 10-bit
    // format (p010le) that fails `CreateInputBuffer: invalid param (8)`
    // (see WebmGenerator#121 / gyroflow#1029). Forcing format=yuv420p in
    // the graph makes the encoder's input unambiguously NV12, which also
    // keeps libx264 and every HLS player non-black.
    format!(
        "[v{i}]scale={w}:{h}:force_original_aspect_ratio=decrease,pad={w}:{h}:(ow-iw)/2:(oh-ih)/2,format=yuv420p{upload}[v{i}out]",
        w = tier.width,
        h = tier.height,
        upload = video_enc.filter_suffix(),
    )
}

// One param per command knob; bundling them would hide per-knob semantics at
// every call site (deliberate style exception, same as
// `TrickplayService::new`).
#[allow(clippy::too_many_arguments)]
fn build_hls_command(
    input: &Path,
    output_dir: &Path,
    tiers: &[RenditionTier],
    video_enc: &crate::hardware::LadderEncoder,
    audio: HlsAudioMode,
    start_seconds: f64,
    audio_channels: Option<i64>,
    filter_complex: &str,
) -> std::process::Command {
    let mut cmd = std::process::Command::new("ffmpeg");

    // Fast input seek: `-ss` before `-i` seeks the demuxer, so a lazy
    // transcode starts at the requested position instead of from the file
    // beginning (resume / far seeks). Keyframe granularity is fine — GOPs
    // are 48 frames (~2s), well inside a 6s segment.
    if start_seconds > 0.0 {
        cmd.arg("-ss").arg(format!("{start_seconds:.3}"));
    }

    cmd.arg("-hide_banner")
        .arg("-loglevel")
        .arg("error")
        // Hardware source decode: decode on the same GPU that
        // encodes the ladder, offloading the CPU-heavy part of a session.
        // Must precede `-i`. VAAPI's `-vaapi_device` (in `input_flags`)
        // doubles as the decode device init.
        .args(video_enc.decode_flags());
    // Fix F (full-GPU ladder): keep decoded frames on the GPU so
    // `scale_vaapi` + the surface-fed encoder never round-trip through RAM.
    // Only emitted for the VAAPI GPU ladder — the CPU chain keeps
    // auto-download (decode_flags deliberately omits this).
    if video_enc.uses_gpu_ladder() {
        cmd.arg("-hwaccel_output_format").arg("vaapi");
    }
    cmd.args(&video_enc.input_flags)
        .arg("-i")
        .arg(crate::transcode::anchored_input(input))
        .arg("-filter_complex")
        .arg(filter_complex);

    // Map each scaled video output with its own encoded audio copy. The
    // audio is re-encoded per variant because the HLS muxer rejects a single
    // audio stream referenced by more than one variant definition ("Same
    // elementary stream found more than once in two different variant
    // definitions") — the shared-audio form made every multi-tier session
    // fail on sources above 480p, on every ffmpeg version tested.
    for (i, tier) in tiers.iter().enumerate() {
        cmd.arg("-map").arg(format!("[v{i}out]"));
        cmd.arg(format!("-c:v:{i}")).arg(video_enc.name);
        // Force 8-bit 4:2:0. Both h264_nvenc (NVENC requires NV12/limited
        // input unless it can negotiate otherwise) and libx264 fall apart on
        // high-bit-depth / unusual source formats: h264_nvenc's
        // `CreateInputBuffer` fails with `invalid param` and the libx264
        // fallback can yield a black video track. This also matches what
        // every HLS player (hls.js / MSE) expects, so forcing it keeps the
        // ladder decodable and non-black on any source.
        // `-pix_fmt:v:{i}` — the `v:` prefix targets the i-th *video* output.
        // A bare numeric specifier (`-pix_fmt:1`) resolves to the output
        // stream index, which is an audio stream here (maps interleave
        // `[v0]`, `a:0`, `[v1]`, `a:1`), so ffmpeg silently drops it on every
        // tier past the first.
        // Skipped for surface-fed encoders (VAAPI): the graph's
        // `format=nv12,hwupload` owns the input format, and a separate
        // `-pix_fmt` on the output would fight it. See
        // `LadderEncoder::allows_pixel_format_override`.
        if video_enc.allows_pixel_format_override() {
            cmd.arg(format!("-pix_fmt:v:{i}")).arg("yuv420p");
        }
        // Per-mechanism device flags (e.g. `-gpu 0`, `-vaapi_device …`). These
        // are mechanism-global options — passed bare, ffmpeg applies them to
        // every encoder instance of that mechanism.
        for flag in &video_enc.flags {
            cmd.arg(flag);
        }
        cmd.arg(format!("-b:v:{i}"))
            .arg(format!("{}k", tier.video_bitrate_kbps));
        // GOP control. `-g` (gop_size) is a generic option both libx264 and
        // h264_nvenc accept. `-keyint_min` and `-flags:+cgop` are libx264/
        // x264-targeted and NOT part of the h264_nvenc option set — passing
        // them to NVENC makes its ValidateSettings reject the encoder config
        // (`CreateInputBuffer failed: invalid param (8)`), which is why the
        // init probe (no such flags) passes while the real session fails and
        // falls back to software. NVENC preserves clean seeking via `-g`.
        // Same `v:`-prefix reasoning as `-pix_fmt` above — `-g:1` would land
        // on the tier-0 audio stream and be dropped ("has not been used for
        // any stream"), leaving the lower tiers on default GOPs.
        cmd.arg(format!("-g:v:{i}")).arg("48");
        // x264/x265 share the `-keyint_min`/`-flags:+cgop` vocabulary
        // (verified against ffmpeg 8/9); libaom-av1 doesn't — it gets the
        // generic `-g` only.
        if matches!(video_enc.name, "libx264" | "libx265") {
            cmd.arg(format!("-keyint_min:v:{i}")).arg("48");
            // Force closed GOPs so segments are independently decodable.
            cmd.arg(format!("-flags:v:{i}")).arg("+cgop");
        }
        cmd.arg("-map").arg("0:a:0");
        // Audio per variant: passthrough copies the source's
        // primary audio bitstream into every variant (`-c:a copy` — the HLS
        // muxer accepts the same input stream copied per variant, verified on
        // ffmpeg 8/9, and the auto-generated master playlist's CODECS reports
        // the real codec). The re-encode path keeps the per-variant encoder +
        // 128k bitrate; the bitrate is meaningless for copy, so it is omitted.
        match audio {
            HlsAudioMode::Reencode(encoder) => {
                cmd.arg(format!("-c:a:{i}")).arg(encoder);
                cmd.arg(format!("-b:a:{i}")).arg("128k");
                // Issue 20: ADTS (the AAC-in-TS container) can't represent
                // channel configurations > 7 — a 5.1.2/7.1.4 source (8ch)
                // made every ladder stage die with "channelConfiguration > 7
                // is not supported in ADTS" and the session never started.
                // Downmix to 6ch (5.1) when the source exceeds it; 5.1 and
                // below pass through untouched (a `-ac 6` on stereo would
                // UP-mix, which is why the cap is data-driven). The `a:`
                // stream prefix is load-bearing: maps interleave `[v0]`,
                // `a:0`, `[v1]`, `a:1`, so a bare numeric specifier
                // (`-ac:0`) resolves to the tier's VIDEO stream and ffmpeg
                // silently drops it (verified on ffmpeg 8.0) — the cap must
                // target the i-th AUDIO output, like `-c:a:{i}`/`-b:a:{i}`.
                if audio_channels.is_some_and(|ch| ch > 6) {
                    cmd.arg(format!("-ac:a:{i}")).arg("6");
                }
                // Issue 21: ac3/eac3 decode to `5.1(side)` (SL/SR surround),
                // which the native AAC encoder can't express as a standard
                // ADTS channel config — it emits a Program Config Element
                // (channel_configuration=0), and hls.js (no PCE parser) fails
                // the first segment with `CHUNK_DEMUXER_ERROR_APPEND_FAILED`.
                // Normalizing 6ch to the standard 5.1 layout (BL/BR) is a pure
                // channel reorder for 5.1(side) and a no-op for aac 5.1.
                // Verified on ffmpeg 8.0.1: ADTS config 6, layout 5.1. 7/8ch
                // sources are covered by the >6 cap above (`-ac 6` downmixes
                // to standard 5.1 — The Martian proves the output plays).
                if audio_channels.is_some_and(|ch| ch == 6) {
                    cmd.arg(format!("-filter:a:{i}"))
                        .arg("aformat=channel_layouts=5.1");
                }
            }
            HlsAudioMode::Passthrough => {
                cmd.arg(format!("-c:a:{i}")).arg("copy");
            }
        }
    }

    // Software x264 gets a fast preset so the first segment lands quickly
    // (the master playlist appears only after it, and playback start waits
    // on it); the `v` stream specifier applies it to every video output.
    // Hardware encoders use their own preset vocabulary — left at defaults.
    cmd.args(encoder_preset_args(video_enc.name));

    // HLS muxer settings.
    cmd.arg("-f").arg("hls");
    cmd.arg("-hls_time").arg("6");
    cmd.arg("-hls_list_size").arg("0"); // keep all segments in playlist
                                        // `temp_file` (R3e): ffmpeg writes each segment (and playlist) to a
                                        // temporary name and renames only once it is closed, so the final `.ts`
                                        // name never refers to a partially-written segment — a guessed/early URL
                                        // cannot observe a half-flushed file. The serving route additionally
                                        // requires the segment to be referenced by its playlist.
                                        // Verified against the ffmpeg 8 muxer docs / `ffmpeg -h muxer=hls`.
    cmd.arg("-hls_flags").arg("independent_segments+temp_file");
    cmd.arg("-hls_segment_type").arg("mpegts"); //  ts segments

    // var_stream_map: one variant per (video, audio) pair, each NAMED after
    // its tier so that ffmpeg's `%v` in the segment/playlist filename patterns
    // expands to the resolution label (1080p/720p/480p) instead of the numeric
    // variant index (0/1/2). Per-type indices line up because the maps are
    // interleaved above — variant i is the i-th video with the i-th audio.
    // Naming matters: the code creates tier dirs by `tier.name`, and the client
    // (and master playlist) reference playlists by those labels — a numeric
    // `%v` would point every tier at 0/1/2 and the player's 720p/480p quality
    // switch would 404.
    let var_stream_parts: Vec<String> = (0..tiers.len())
        .map(|i| format!("v:{i},a:{i},name:{}", tiers[i].name))
        .collect();
    cmd.arg("-var_stream_map").arg(var_stream_parts.join(" "));

    // Master playlist: written by ffmpeg as master.m3u8 in the output dir.
    // ffmpeg's auto-generated master playlist uses relative URLs.
    // Each variant playlist is written as {tier_name}/playlist.m3u8.
    cmd.arg("-master_pl_name").arg("master.m3u8");

    // Segment filename pattern: %v/segment_%03d.ts
    cmd.arg("-hls_segment_filename")
        .arg(format!("{}/%v/segment_%03d.ts", output_dir.display()));

    // Variant playlist paths: %v expands to the variant stream index label.
    // We use a pattern that puts each variant playlist in its tier subdir.
    cmd.arg(format!("{}/%v/playlist.m3u8", output_dir.display()));

    cmd
}

/// How a transcode's startup wait ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartupState {
    /// The process exited (any status) within the grace — a startup failure
    /// or a legitimately completed short tail, both owned by the caller's
    /// exit logic.
    Exited,
    /// The master playlist appeared while the process was still running:
    /// ffmpeg only writes it after the ladder's first segment is encoded, so
    /// the stage is proven healthy. This is the fast path — a healthy session
    /// returns as soon as its first segment lands instead of burning the
    /// whole grace.
    Ready,
    /// The grace elapsed with the process still running and no master
    /// playlist yet (a slow first segment) — the stage is alive, just not
    /// ready; the caller's bounded manifest wait takes over.
    Running,
}

/// Poll interval for the startup wait: fine enough to return on a ~200–500 ms
/// first segment, cheap enough to run one `try_wait` + `stat` pair per tick.
const STARTUP_POLL: Duration = Duration::from_millis(100);

/// Wait up to `grace` for the transcode to either exit or write its master
/// playlist, whichever comes first.
///
/// A healthy hardware encoder never exits, so waiting only for an exit burns
/// the whole grace on every session start. The master playlist is a positive
/// health signal — ffmpeg writes `master.m3u8` only after the ladder has
/// encoded its first segment — so [`StartupState::Ready`] lets the caller
/// return as soon as the encoder proves itself.
///
/// An exit always wins over a written playlist: a process that died after
/// writing one is still a startup failure (non-zero) or a completed tail
/// (zero), and the caller's existing exit logic must handle it.
pub async fn wait_for_startup(
    handle: &mut HlsTranscodeHandle,
    master_playlist: &Path,
    grace: Duration,
) -> std::io::Result<StartupState> {
    let deadline = tokio::time::Instant::now() + grace;
    loop {
        if handle.try_wait()?.is_some() {
            return Ok(StartupState::Exited);
        }
        if tokio::fs::try_exists(master_playlist)
            .await
            .unwrap_or(false)
        {
            return Ok(StartupState::Ready);
        }
        if tokio::time::Instant::now() >= deadline {
            return Ok(StartupState::Running);
        }
        tokio::time::sleep(STARTUP_POLL).await;
    }
}

/// Decide whether a fast transcode exit (inside the startup grace) is a
/// genuine startup failure — the only case the session's encoder-fallback
/// chain should retry. A SUCCESSFUL exit — master written (a legitimately
/// completed tail-anchored session: skip-credits-to-EOF, scrub into the
/// final seconds) or NOT (the dead-anchor shape: nothing to encode) — is an
/// anchor/source property owned by the anchor check, never the ladder:
/// cascading it respawns every fallback stage at the same dead anchor and
/// strands the session on software once the anchor backs off into content
/// (the endless-loading reports, v1 retest 2026-09-02/03, observed in the
/// wild as `exit_code 0 "failed at startup"` twice in a row). Only a
/// NON-ZERO exit retries the next ladder stage.
pub fn should_fallback_on_fast_exit(exit_success: bool) -> bool {
    !exit_success
}

// ---------------------------------------------------------------------------
// Session directory management
// ---------------------------------------------------------------------------

/// Create a new session directory under `cache_dir` with a unique UUID name.
pub async fn create_session_dir(cache_dir: &Path) -> Result<PathBuf, HlsError> {
    let uuid = new_session_id();
    let dir = cache_dir.join(&uuid);
    tokio::fs::create_dir_all(&dir).await.map_err(|e| {
        HlsError::IoError(format!(
            "failed to create session dir {}: {e}",
            dir.display()
        ))
    })?;
    Ok(dir)
}

/// Generate a random UUID v4 session ID.
fn new_session_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// True when `id` is a well-formed UUID — HLS session ids are UUID v4
/// (see [`new_session_id`]).
///
/// The serving route validates the URL `session_id` segment against this
/// before joining it into the cache dir: a non-UUID segment (e.g. `..`) must
/// never reach the filesystem, or the traversal guard could be sidestepped
/// by choosing the attacker's own parent as the session dir.
pub fn is_valid_session_id(id: &str) -> bool {
    uuid::Uuid::parse_str(id).is_ok()
}

/// Lexically resolve an HLS file path inside a session directory.
///
/// `file_path` is the wildcard tail of `GET /api/v1/hls/:session_id/*path`,
/// so it arrives with a leading `/`; one leading slash is stripped. The path
/// is accepted only when:
///
/// - it contains no `..` (parent-dir) component,
/// - it contains no NUL byte (never a valid filesystem path), and
/// - after joining, the result still starts with `session_dir` (this rejects
///   absolute paths that would replace the base via [`Path::join`]).
///
/// `None` means the path is hostile and must be rejected. A caller must still
/// canonicalize before opening to catch symlink escapes; this function is the
/// lexical guard that runs first.
pub fn resolve_session_file_path(session_dir: &Path, file_path: &str) -> Option<PathBuf> {
    if file_path.contains('\0') {
        return None;
    }
    let relative = file_path.strip_prefix('/').unwrap_or(file_path);
    if Path::new(relative)
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return None;
    }
    let resolved = session_dir.join(relative);
    resolved.starts_with(session_dir).then_some(resolved)
}

/// Whether an HLS media playlist references `segment_file` as one of its
/// segment entries.
///
/// ffmpeg's HLS muxer appends a segment's `#EXTINF` + filename only after the
/// segment file is closed, so membership in the playlist is the completion
/// manifest (R3e) — combined with the muxer's `temp_file` flag, the final
/// `.ts` name never holds a partial segment.
pub fn playlist_references_segment(playlist: &str, segment_file: &str) -> bool {
    playlist.lines().any(|line| {
        let line = line.trim();
        !line.is_empty() && !line.starts_with('#') && line == segment_file
    })
}

/// Whether `file_path` names a COMPLETE segment inside `session_dir` (R3e).
///
/// A `.ts` is servable only when:
/// - the path resolves inside the session dir (the lexical guard), and
/// - its tier playlist references it (the completion marker), and
/// - the file is non-empty.
///
/// A guessed/future segment name (`segment_999.ts`), a segment still being
/// written, and a `.ts` outside a tier dir all report `false` → 404, so a
/// client can never receive a truncated segment.
pub async fn segment_is_complete(session_dir: &Path, file_path: &str) -> bool {
    let Some(resolved) = resolve_session_file_path(session_dir, file_path) else {
        return false;
    };
    let Some(file_name) = resolved.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    if !file_name.ends_with(".ts") {
        return false;
    }
    let Some(tier_dir) = resolved.parent().filter(|p| *p != session_dir) else {
        // A `.ts` at the session root is never a produced segment (ffmpeg
        // writes them under a tier dir).
        return false;
    };
    let playlist = match tokio::fs::read_to_string(tier_dir.join("playlist.m3u8")).await {
        Ok(playlist) => playlist,
        Err(_) => return false,
    };
    if !playlist_references_segment(&playlist, file_name) {
        return false;
    }
    tokio::fs::metadata(&resolved)
        .await
        .map(|meta| meta.len() > 0)
        .unwrap_or(false)
}

/// Clean up session directories whose last access time is older than `ttl`.
///
/// Returns the number of directories removed.
pub async fn cleanup_expired(cache_dir: &Path, ttl: Duration) -> Result<u64, HlsError> {
    let now = SystemTime::now();
    let cutoff = now.checked_sub(ttl).unwrap_or(UNIX_EPOCH);

    let mut removed: u64 = 0;

    let mut entries = tokio::fs::read_dir(cache_dir).await.map_err(|e| {
        HlsError::IoError(format!(
            "failed to read cache dir {}: {e}",
            cache_dir.display()
        ))
    })?;

    while let Some(entry) = entries
        .next_entry()
        .await
        .map_err(|e| HlsError::IoError(format!("failed to read dir entry: {e}")))?
    {
        // Async file-type probe (never a blocking std::fs stat on the executor).
        let is_dir = match entry.file_type().await {
            Ok(ft) => ft.is_dir(),
            Err(_) => continue,
        };
        if !is_dir {
            continue;
        }

        let modified = match entry.metadata().await {
            Ok(m) => match m.modified() {
                Ok(t) => t,
                Err(_) => continue,
            },
            Err(_) => continue,
        };

        if modified < cutoff {
            let path = entry.path();
            if let Err(e) = tokio::fs::remove_dir_all(&path).await {
                tracing::warn!(
                    path = %path.display(),
                    error = %e,
                    "failed to clean up expired HLS session directory"
                );
            } else {
                removed += 1;
                tracing::debug!(
                    path = %path.display(),
                    "cleaned up expired HLS session"
                );
            }
        }
    }

    Ok(removed)
}

/// Touch a session directory (update its mtime) to signal activity.
///
/// Called on each segment/playlist request to keep the session alive.
/// `cleanup_expired` keys off the **directory's** mtime, so this updates the
/// directory itself rather than writing a marker file inside it.
///
/// Throttled: segment requests arrive every ~2–6 s per rendition, and the
/// m3u8/segment writes already refresh the dir mtime during active playback.
/// The stat-and-skip below turns the hottest serving path into a single stat
/// between refreshes.
pub async fn touch_session_dir(session_dir: &Path) -> Result<(), HlsError> {
    const TOUCH_INTERVAL: Duration = Duration::from_secs(15);
    if let Ok(meta) = tokio::fs::metadata(session_dir).await {
        if let Ok(modified) = meta.modified() {
            if let Ok(age) = modified.elapsed() {
                if age < TOUCH_INTERVAL {
                    return Ok(());
                }
            }
        }
    }
    // Update the directory's mtime in place — one open + utimensat, no
    // content write (the old marker-file write never changed the dir mtime
    // after its first creation, so it was doing nothing for cleanup).
    let now = SystemTime::now();
    let file = tokio::fs::File::open(session_dir).await.map_err(|e| {
        HlsError::IoError(format!(
            "failed to open session dir {} for touch: {e}",
            session_dir.display()
        ))
    })?;
    // `set_times` is a std-only API; `into_std` hands the open handle over
    // for a single utimensat call (sub-microsecond, no content write). This
    // is the carve-out for a trivial stateless syscall — no
    // spawn_blocking wrapper is warranted for one utimensat.
    file.into_std()
        .await
        .set_times(std::fs::FileTimes::new().set_modified(now))
        .map_err(|e| {
            HlsError::IoError(format!(
                "failed to touch session dir {}: {e}",
                session_dir.display()
            ))
        })?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Playable-content probe (ffprobe process helper)
// ---------------------------------------------------------------------------

/// The name of the first segment a tier playlist references through a REAL
/// (positive-duration) `#EXTINF` entry — the filename is the first non-
/// comment, non-empty line after the entry. `None` when the playlist holds
/// no real segments (a dead anchor writes at most an `#EXTINF:0` junk entry,
/// or nothing at all).
fn first_positive_segment(playlist: &str) -> Option<String> {
    let lines: Vec<&str> = playlist.lines().collect();
    for (i, line) in lines.iter().enumerate() {
        let trimmed = line.trim_start();
        if !trimmed.starts_with("#EXTINF:") {
            continue;
        }
        let positive = trimmed
            .strip_prefix("#EXTINF:")
            .and_then(|rest| rest.split(',').next())
            .and_then(|n| n.trim().parse::<f64>().ok())
            .is_some_and(|value| value > 0.01);
        if !positive {
            continue;
        }
        for next in &lines[i + 1..] {
            let next = next.trim();
            if next.is_empty() || next.starts_with('#') {
                continue;
            }
            return Some(next.to_string());
        }
    }
    None
}

/// Whether a produced media segment actually carries video packets — ffprobe
/// `-count_packets` over its video stream. A dead-zone tail session (anchor
/// past the video's last frame) can write positive-`#EXTINF` segments that
/// are AUDIO ONLY — an audio track running past the video end (observed: a
/// ~19 s audio tail on 13RW S01E01, whose container duration outlives the
/// video): the playlist says "content", but a client that never receives a
/// video frame stalls at loading forever. `Some(true)` = real video packets;
/// `Some(false)` = a video stream with zero packets, or no video stream at
/// all; `None` = ffprobe itself failed to run — the caller decides the
/// fallback.
async fn segment_has_video(ffprobe: &Path, segment: &Path) -> Option<bool> {
    // Bounded like the trickplay runner's `resolve_video_stream` probe — this
    // runs inside the slot-holding anchor retry, so an unbounded subprocess
    // would pin the single transcode slot on a stalled probe.
    let output = match tokio::time::timeout(
        std::time::Duration::from_secs(15),
        tokio::process::Command::new(ffprobe)
            .args([
                "-v",
                "error",
                "-count_packets",
                "-show_entries",
                "stream=codec_type,nb_read_packets",
                "-of",
                "csv=p=0",
            ])
            .arg(segment)
            .output(),
    )
    .await
    {
        Ok(Ok(out)) if out.status.success() => out,
        _ => return None,
    };
    let stdout = String::from_utf8_lossy(&output.stdout);
    for line in stdout.lines() {
        let Some(rest) = line.trim().strip_prefix("video,") else {
            continue;
        };
        // `nb_read_packets` prints "N/A" when the mapped video stream holds
        // zero packets (a dead anchor's empty video track) — both shapes mean
        // no playable video.
        let packets = rest.trim().parse::<u64>().unwrap_or(0);
        return Some(packets > 0);
    }
    Some(false)
}

/// Whether any rendition of the session has produced a REAL, playable
/// segment — a media playlist under a tier dir with a positive-`#EXTINF`
/// entry whose segment actually carries video packets. The anchor retry keys
/// on this: a dead anchor makes ffmpeg exit in ~0.2 s having written at most
/// an `#EXTINF:0` junk segment (or nothing at all) — or, when an audio track
/// outlives the video, positive-`#EXTINF` audio-only segments — and neither
/// may look like a healthy completed tail.
///
/// ffprobe is injectable for tests. All tiers encode the same source, so the
/// first segment that answers definitively decides; when every probe fails
/// (ffprobe hiccup, a segment raced the flush) the playlist-only verdict
/// stands, so a healthy session is never churned by a probe failure.
async fn session_has_playable_content_with_ffprobe(session_dir: &Path, ffprobe: &Path) -> bool {
    let Ok(mut tiers) = tokio::fs::read_dir(session_dir).await else {
        return false;
    };
    let mut candidates: Vec<PathBuf> = Vec::new();
    while let Ok(Some(entry)) = tiers.next_entry().await {
        if !entry.file_type().await.map(|t| t.is_dir()).unwrap_or(false) {
            continue;
        }
        let Ok(text) = tokio::fs::read_to_string(entry.path().join("playlist.m3u8")).await else {
            continue;
        };
        if let Some(file) = first_positive_segment(&text) {
            candidates.push(entry.path().join(file));
        }
    }
    if candidates.is_empty() {
        return false; // no real segments anywhere — the dead-anchor junk shape
    }
    for segment in &candidates {
        if let Some(has_video) = segment_has_video(ffprobe, segment).await {
            return has_video;
        }
    }
    // Candidates existed but every probe failed — trust the playlist, as
    // before the video check existed.
    true
}

/// [`session_has_playable_content_with_ffprobe`] with ffprobe from `PATH`.
pub async fn session_has_playable_content(session_dir: &Path) -> bool {
    session_has_playable_content_with_ffprobe(session_dir, Path::new(crate::probe::FFPROBE)).await
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rendition_ladder_has_three_tiers() {
        assert_eq!(RENDITION_LADDER.len(), 3);
    }

    // ---- Property tests: untrusted HLS paths and session ids ----

    use proptest::prelude::*;
    use proptest::test_runner::{Config, RngAlgorithm, TestRng, TestRunner};

    /// Run one property with a fixed seed and a CI-sized case count.
    fn assert_property<S: Strategy>(
        strategy: S,
        check: impl Fn(S::Value) -> Result<(), TestCaseError>,
    ) {
        let config = Config {
            cases: 128,
            ..Config::default()
        };
        let rng = TestRng::deterministic_rng(RngAlgorithm::ChaCha);
        let mut runner = TestRunner::new_with_rng(config, rng);
        runner
            .run(&strategy, check)
            .expect("property must hold for every generated HLS path");
    }

    fn arbitrary_file_path() -> impl Strategy<Value = String> {
        prop_oneof![
            4 => proptest::collection::vec(any::<char>(), 0..80).prop_map(String::from_iter),
            1 => proptest::sample::select(vec![
                String::new(),
                "master.m3u8".to_owned(),
                "1080p/segment_000.ts".to_owned(),
                "..".to_owned(),
                "../other/file.m3u8".to_owned(),
                "a/../../b.ts".to_owned(),
                "/etc/passwd".to_owned(),
                "//etc/passwd".to_owned(),
                "/../outside.ts".to_owned(),
                "./..".to_owned(),
                "..\\windows\\system32".to_owned(),
                "foo..bar.ts".to_owned(),
                "a\u{0}b.ts".to_owned(),
                "\u{0}".to_owned(),
            ]),
        ]
    }

    /// The lexical guard never panics and can never return a path outside the
    /// session dir. A NUL-containing path is rejected outright; any `..`
    /// component is rejected; an absolute tail (`//etc/passwd`) that would
    /// replace the base via `Path::join` is rejected.
    #[test]
    fn session_file_paths_can_never_escape_the_session_dir() {
        let session_dir = Path::new("/cache/hls/6f1c9a3e-0000-4000-8000-000000000000");
        assert_property(arbitrary_file_path(), |file_path| {
            let resolved = resolve_session_file_path(session_dir, &file_path);
            if file_path.contains('\0') {
                prop_assert_eq!(resolved, None);
                return Ok(());
            }
            if let Some(resolved) = resolved {
                prop_assert!(
                    resolved.starts_with(session_dir),
                    "resolved path escaped the session dir: {file_path:?} -> {resolved:?}"
                );
                let relative = file_path.strip_prefix('/').unwrap_or(&file_path);
                prop_assert!(
                    !Path::new(relative)
                        .components()
                        .any(|c| matches!(c, std::path::Component::ParentDir)),
                    "a `..` component must be rejected: {file_path:?}"
                );
            }
            Ok(())
        });
    }

    fn arbitrary_session_id() -> impl Strategy<Value = String> {
        prop_oneof![
            4 => proptest::collection::vec(any::<char>(), 0..64).prop_map(String::from_iter),
            1 => proptest::sample::select(vec![
                String::new(),
                "..".to_owned(),
                "../6f1c9a3e-0000-4000-8000-000000000000".to_owned(),
                "/etc/passwd".to_owned(),
                "6f1c9a3e-0000-4000-8000-000000000000".to_owned(),
                "6f1c9a3e000040008000000000000000".to_owned(),
                "{6f1c9a3e-0000-4000-8000-000000000000}".to_owned(),
                "a\u{0}b".to_owned(),
            ]),
        ]
    }

    /// An accepted session id is always a single normal path component, so
    /// joining it under the cache dir stays there — no `..`, separator or NUL
    /// can ever be a valid id.
    #[test]
    fn accepted_session_ids_are_a_single_safe_component() {
        let cache_dir = Path::new("/cache/hls");
        assert_property(arbitrary_session_id(), |session_id| {
            if is_valid_session_id(&session_id) {
                let components: Vec<_> = Path::new(&session_id).components().collect();
                prop_assert_eq!(components.len(), 1, "session id {:?}", session_id);
                prop_assert!(matches!(components[0], std::path::Component::Normal(_)));
                prop_assert!(!session_id.contains('\0'));
                let joined = cache_dir.join(&session_id);
                prop_assert!(joined.starts_with(cache_dir));
            }
            Ok(())
        });
    }

    #[tokio::test]
    async fn segment_completeness_requires_a_playlist_reference_and_bytes() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let session = tmp.path().join("session");
        let tier = session.join("720p");
        tokio::fs::create_dir_all(&tier).await.unwrap();

        // A referenced, non-empty segment is complete.
        tokio::fs::write(tier.join("segment_000.ts"), b"full segment")
            .await
            .unwrap();
        tokio::fs::write(
            tier.join("playlist.m3u8"),
            "#EXTM3U\n#EXT-X-VERSION:3\n#EXTINF:6.000000,\nsegment_000.ts\n",
        )
        .await
        .unwrap();
        assert!(segment_is_complete(&session, "720p/segment_000.ts").await);

        // A guessed/future segment (on disk, not yet in the playlist) is not
        // served — the R3e partial-segment guard.
        tokio::fs::write(tier.join("segment_001.ts"), b"partial")
            .await
            .unwrap();
        assert!(!segment_is_complete(&session, "720p/segment_001.ts").await);

        // A referenced but empty segment is incomplete too.
        tokio::fs::write(tier.join("segment_002.ts"), b"")
            .await
            .unwrap();
        tokio::fs::write(
            tier.join("playlist.m3u8"),
            "#EXTM3U\n#EXTINF:6.0,\nsegment_000.ts\n#EXTINF:6.0,\nsegment_002.ts\n",
        )
        .await
        .unwrap();
        assert!(!segment_is_complete(&session, "720p/segment_002.ts").await);

        // `.ts` at the session root / unknown tier / traversal: never complete.
        assert!(!segment_is_complete(&session, "segment_000.ts").await);
        assert!(!segment_is_complete(&session, "360p/segment_000.ts").await);
        assert!(!segment_is_complete(&session, "../720p/segment_000.ts").await);
    }

    #[test]
    fn playlist_reference_parser_ignores_tags_comments_and_blank_lines() {
        let playlist = "#EXTM3U\n#EXTINF:6.0,\nsegment_000.ts\n\n#EXT-X-ENDLIST\n";
        assert!(playlist_references_segment(playlist, "segment_000.ts"));
        assert!(!playlist_references_segment(playlist, "#EXTINF:6.0,"));
        assert!(!playlist_references_segment(playlist, "segment_001.ts"));
    }

    #[test]
    fn build_hls_command_marks_segments_temporary_until_closed() {
        // R3e: the muxer renames a segment only after it is complete, so a
        // guessed URL never observes a partial `.ts`.
        let args: Vec<String> = build_hls_command(
            Path::new("/media/in.mkv"),
            Path::new("/cache/sess"),
            &RENDITION_LADDER[0..1],
            &crate::hardware::LadderEncoder::software(),
            HlsAudioMode::Reencode("aac"),
            0.0,
            None,
            "[0:v]split=1[v0];[v0]scale=1920:1080[v0out]",
        )
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
        let flags = args
            .iter()
            .position(|a| a == "-hls_flags")
            .map(|i| args[i + 1].clone())
            .expect("-hls_flags must be emitted");
        assert!(
            flags.split('+').any(|flag| flag == "temp_file"),
            "segments must be renamed only when complete, got {flags}"
        );
        assert!(
            flags.split('+').any(|flag| flag == "independent_segments"),
            "independent segments stay enabled, got {flags}"
        );
        assert_eq!(
            args.iter()
                .position(|a| a == "-hls_list_size")
                .map(|i| args[i + 1].as_str()),
            Some("0"),
            "the playlist must keep every referenced segment"
        );
    }

    #[test]
    fn encoder_preset_args_sets_fast_preset_for_software_encoders() {
        // WI-7: libx264 and libx265 share the `-preset` vocabulary; libaom-av1
        // uses `-cpu-used` instead (verified against ffmpeg 8/9).
        assert_eq!(encoder_preset_args("libx264"), &["-preset:v", "veryfast"]);
        assert_eq!(encoder_preset_args("libx265"), &["-preset:v", "veryfast"]);
        assert_eq!(encoder_preset_args("libaom-av1"), &["-cpu-used:v", "8"]);
    }

    #[test]
    fn encoder_preset_args_leaves_hardware_encoders_at_defaults() {
        assert!(encoder_preset_args("h264_nvenc").is_empty());
        assert!(encoder_preset_args("hevc_nvenc").is_empty());
        assert!(encoder_preset_args("hevc_vaapi").is_empty());
        assert!(encoder_preset_args("av1_vaapi").is_empty());
    }

    #[test]
    fn active_tiers_caps_at_source_height() {
        // 720p source → only 720p and 480p tiers (no 1080p).
        let tiers = active_tiers(720);
        assert_eq!(tiers.len(), 2);
        assert_eq!(tiers[0].name, "720p");
        assert_eq!(tiers[1].name, "480p");
    }

    #[test]
    fn active_tiers_480p_source_gets_only_480p() {
        let tiers = active_tiers(480);
        assert_eq!(tiers.len(), 1);
        assert_eq!(tiers[0].name, "480p");
    }

    #[test]
    fn active_tiers_below_480p_returns_empty() {
        // Source is too low-res for any tier.
        let tiers = active_tiers(240);
        assert!(tiers.is_empty());
    }

    /// Issue 10: a source below the ladder floor gets a passthrough tier at
    /// its own resolution instead of an empty ladder (which 422'd every SD
    /// stream, e.g. a 720×404 FLV).
    #[test]
    fn resolve_tiers_below_floor_returns_source_passthrough() {
        // The production repro: 720×404 FLV episode — 404p is under the 480p
        // floor, so the ladder is empty and a source tier takes over.
        let tiers = resolve_tiers(720, 404);
        assert_eq!(tiers.len(), 1, "exactly one passthrough tier expected");
        assert_eq!(tiers[0].name, "source");
        assert_eq!(tiers[0].width, 720);
        assert_eq!(tiers[0].height, 404);
    }

    #[test]
    fn resolve_tiers_rounds_odd_dims_down_to_even() {
        // yuv420p/nv12 need even dims — 721×405 becomes 720×404.
        let tiers = resolve_tiers(721, 405);
        assert_eq!(tiers.len(), 1);
        assert_eq!(tiers[0].width, 720);
        assert_eq!(tiers[0].height, 404);
    }

    #[test]
    fn resolve_tiers_keeps_downscale_ladder_when_it_fits() {
        // A 720p source keeps the normal downscale tiers — no passthrough.
        let tiers = resolve_tiers(1280, 720);
        assert_eq!(tiers.len(), 2);
        assert_eq!(tiers[0].name, "720p");
        assert_eq!(tiers[1].name, "480p");
    }

    #[test]
    fn resolve_tiers_unknown_source_height_stays_empty() {
        // No tech info → same NoActiveTiers behavior as before (nothing to
        // encode against).
        assert!(resolve_tiers(0, 0).is_empty());
    }

    #[test]
    fn active_tiers_1080p_source_gets_all_three() {
        let tiers = active_tiers(1080);
        assert_eq!(tiers.len(), 3);
        assert_eq!(tiers[0].name, "1080p");
        assert_eq!(tiers[1].name, "720p");
        assert_eq!(tiers[2].name, "480p");
    }

    #[test]
    fn active_tiers_2160p_source_still_gets_all_three() {
        // 4K source — we don't have a 4K tier, so cap at 1080p.
        let tiers = active_tiers(2160);
        assert_eq!(tiers.len(), 3);
    }

    #[test]
    fn active_tiers_above_1080p_caps_correctly() {
        // A common case: 1440p monitor recording. Should still get 1080p.
        let tiers = active_tiers(1440);
        assert_eq!(tiers.len(), 3);
        assert_eq!(tiers[0].name, "1080p");
    }

    #[test]
    fn rendition_ladder_bandwidth_is_monotonic() {
        // Higher quality tiers must have higher bandwidth values
        // so clients can make correct adaptation decisions.
        for w in RENDITION_LADDER.windows(2) {
            assert!(
                w[0].bandwidth > w[1].bandwidth,
                "{} bandwidth {} should be > {} bandwidth {}",
                w[0].name,
                w[0].bandwidth,
                w[1].name,
                w[1].bandwidth,
            );
        }
    }

    #[tokio::test]
    async fn cleanup_removes_expired_dirs() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let cache = tmp.path().join("hls");

        // Create a session dir and set its mtime to 2 hours ago.
        let old_dir = cache.join("old-session");
        tokio::fs::create_dir_all(&old_dir).await.unwrap();

        // Set mtime to the past.
        let past = SystemTime::now()
            .checked_sub(Duration::from_secs(7200))
            .unwrap();
        let file = std::fs::File::open(&old_dir).expect("open old session dir");
        file.set_times(std::fs::FileTimes::new().set_modified(past))
            .expect("set old session mtime");

        // Create a fresh session dir (just created = now).
        let fresh_dir = cache.join("fresh-session");
        tokio::fs::create_dir_all(&fresh_dir).await.unwrap();

        // Cleanup with 1-hour TTL.
        let removed = cleanup_expired(&cache, Duration::from_secs(3600))
            .await
            .expect("cleanup should succeed");

        assert_eq!(removed, 1, "only the old session should be removed");
        assert!(
            !old_dir.try_exists().unwrap_or(false),
            "old session dir should be deleted"
        );
        assert!(
            fresh_dir.try_exists().unwrap_or(false),
            "fresh session dir should still exist"
        );
    }

    /// Integration test: start an HLS transcode with real ffmpeg and verify
    /// the expected output files are created. Skips if ffmpeg is not on PATH.
    #[tokio::test]
    async fn hls_transcode_produces_segments_and_master_playlist() {
        // Check if ffmpeg is available.
        let has_ffmpeg = tokio::process::Command::new("ffmpeg")
            .arg("-version")
            .output()
            .await
            .map(|o| o.status.success())
            .unwrap_or(false);

        if !has_ffmpeg {
            eprintln!(
                "skipping hls_transcode_produces_segments_and_master_playlist: ffmpeg not found"
            );
            return;
        }

        // Create a short test video using ffmpeg (1 second, test pattern).
        let tmp = tempfile::tempdir().expect("tempdir");
        let input = tmp.path().join("test_input.mp4");
        let output_dir = tmp.path().join("hls_output");
        tokio::fs::create_dir_all(&output_dir).await.unwrap();

        // Generate a minimal test video (1280x720, 2 seconds) — a 720p
        // source yields two active tiers, which is the path that exercises
        // the per-variant audio mapping.
        let gen_status = tokio::process::Command::new("ffmpeg")
            .args([
                "-f",
                "lavfi",
                "-i",
                "testsrc=duration=2:size=1280x720:rate=30",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=2",
                "-c:v",
                "libx264",
                "-c:a",
                "aac",
                "-t",
                "2",
                "-y",
            ])
            .arg(&input)
            .status()
            .await
            .expect("failed to spawn ffmpeg for test input");

        if !gen_status.success() {
            eprintln!("skipping hls_transcode_produces_segments_and_master_playlist: failed to generate test input");
            return;
        }

        // Run HLS transcode with tiers capped at source height (720p source
        // → 720p + 480p tiers).
        let tiers = active_tiers(720);
        assert!(
            tiers.len() >= 2,
            "a 720p source should produce at least two active tiers"
        );

        // Convert the static ladder refs to owned tiers for the call — the
        // `tiers` refs are still needed below for the variant-dir loop.
        let tier_owned: Vec<RenditionTier> = tiers.iter().map(|t| (**t).clone()).collect();
        let mut handle = start_hls_transcode(
            &input,
            &output_dir,
            &tier_owned,
            &crate::hardware::LadderEncoder::software(),
            HlsAudioMode::Reencode("aac"),
            0.0,
            None,
        )
        .await
        .expect("HLS transcode should start");

        // Wait for ffmpeg to finish.
        let status = handle.wait().await.expect("ffmpeg should finish");
        assert!(status.success(), "ffmpeg should exit successfully");

        // Verify the master playlist exists.
        let master_pl = output_dir.join("master.m3u8");
        assert!(
            master_pl.exists(),
            "master playlist should exist at {}",
            master_pl.display()
        );

        let master_contents = tokio::fs::read_to_string(&master_pl)
            .await
            .expect("should read master playlist");
        assert!(
            master_contents.contains("#EXTM3U"),
            "master playlist should be valid M3U8"
        );
        assert!(
            master_contents.contains("#EXT-X-STREAM-INF"),
            "master playlist should reference variant streams"
        );

        // Verify variant playlists and segments exist, each under its tier
        // label dir. `-var_stream_map` names variants after `tier.name`, so
        // ffmpeg's `%v` expands to 1080p/720p/480p — matching the dirs the
        // code creates and what the player requests for a quality switch.
        for tier in tiers {
            let vdir = output_dir.join(tier.name);
            let variant_pl = vdir.join("playlist.m3u8");
            assert!(
                variant_pl.exists(),
                "variant playlist should exist at {}",
                variant_pl.display()
            );

            // At least one.ts segment should exist.
            let mut has_segments = false;
            let mut entries = tokio::fs::read_dir(&vdir).await.unwrap();
            while let Ok(Some(entry)) = entries.next_entry().await {
                if entry
                    .file_name()
                    .to_str()
                    .map(|n| n.ends_with(".ts"))
                    .unwrap_or(false)
                {
                    has_segments = true;
                    break;
                }
            }

            assert!(
                has_segments,
                "variant {} should have at least one .ts segment",
                tier.name
            );
        }
    }

    #[tokio::test]
    async fn hls_transcode_passthrough_preserves_ac3_in_the_ladder() {
        //  acceptance (ffmpeg-gated): an ac3 source through the
        // passthrough mode must (a) transcode successfully — the muxer
        // accepts the same audio input copied into every variant — and (b)
        // produce variants whose CODECS + segments carry ac3, not AAC.
        let has_ffmpeg = tokio::process::Command::new("ffmpeg")
            .arg("-version")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .await
            .is_ok();
        if !has_ffmpeg {
            eprintln!(
                "skipping hls_transcode_passthrough_preserves_ac3_in_the_ladder: ffmpeg not found"
            );
            return;
        }

        let tmp = tempfile::tempdir().expect("tempdir");
        let input = tmp.path().join("ac3_input.mkv");
        let output_dir = tmp.path().join("hls_output");
        tokio::fs::create_dir_all(&output_dir).await.unwrap();

        // Generate a minimal h264 + ac3 (5.1) source.
        let gen_status = tokio::process::Command::new("ffmpeg")
            .args([
                "-f",
                "lavfi",
                "-i",
                "testsrc=duration=2:size=1280x720:rate=30",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=2",
                "-c:v",
                "libx264",
                "-c:a",
                "ac3",
                "-ac",
                "6",
                "-b:a",
                "192k",
                "-t",
                "2",
                "-y",
            ])
            .arg(&input)
            .status()
            .await
            .expect("failed to spawn ffmpeg for test input");
        if !gen_status.success() {
            eprintln!("skipping hls_transcode_passthrough_preserves_ac3_in_the_ladder: failed to generate test input");
            return;
        }

        let tiers = active_tiers(720);
        let tier_owned: Vec<RenditionTier> = tiers.iter().map(|t| (**t).clone()).collect();
        let mut handle = start_hls_transcode(
            &input,
            &output_dir,
            &tier_owned,
            &crate::hardware::LadderEncoder::software(),
            HlsAudioMode::Passthrough,
            0.0,
            None,
        )
        .await
        .expect("HLS transcode should start");

        let status = handle.wait().await.expect("ffmpeg should finish");
        assert!(
            status.success(),
            "passthrough ladder must transcode cleanly"
        );

        // The auto-generated master playlist reflects the REAL audio codec
        // (hls.js uses CODECS for capability filtering).
        let master_contents = tokio::fs::read_to_string(output_dir.join("master.m3u8"))
            .await
            .expect("master");
        assert!(
            master_contents.contains("ac-3"),
            "master CODECS must advertise ac-3, got:\n{master_contents}"
        );
        assert!(
            !master_contents.contains("mp4a"),
            "master CODECS must not advertise AAC, got:\n{master_contents}"
        );

        // The segments carry the original ac3 bitstream, not a 128k AAC
        // downconvert.
        let probe_status = tokio::process::Command::new("ffprobe")
            .args([
                "-v",
                "error",
                "-select_streams",
                "a:0",
                "-show_entries",
                "stream=codec_name",
                "-of",
                "csv=p=0",
            ])
            .arg(output_dir.join("720p/segment_000.ts"))
            .output()
            .await
            .expect("ffprobe should run");
        if probe_status.status.success() {
            let stdout = String::from_utf8_lossy(&probe_status.stdout);
            assert!(
                stdout.contains("ac3"),
                "segments must contain ac3 audio, got: {stdout}"
            );
        }
    }

    #[test]
    fn build_hls_command_omits_ss_at_zero_start() {
        let args: Vec<String> = build_hls_command(
            Path::new("/media/in.mkv"),
            Path::new("/cache/sess"),
            &RENDITION_LADDER[0..1],
            &crate::hardware::LadderEncoder::software(),
            HlsAudioMode::Reencode("aac"),
            0.0,
            None,
            "[0:v]split=1[v0];[v0]scale=1920:1080[v0out]",
        )
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();

        assert!(!args.iter().any(|a| a == "-ss"), "no -ss at start 0");
    }

    #[test]
    fn build_hls_command_passthrough_copies_audio_per_variant() {
        //  a whitelisted source audio codec (ac3/eac3) is
        // stream-copied into EVERY variant — the TS muxer accepts the same
        // input stream copied per variant (verified against ffmpeg 8/9), and
        // the per-variant bitrate arg is meaningless for copy so it is
        // omitted.
        let args: Vec<String> = build_hls_command(
            Path::new("/media/in.mkv"),
            Path::new("/cache/sess"),
            &RENDITION_LADDER[0..2],
            &crate::hardware::LadderEncoder::software(),
            HlsAudioMode::Passthrough,
            0.0,
            None,
            "[0:v]split=2[v0][v1];[v0]scale=1920:1080[v0out];[v1]scale=1280:720[v1out]",
        )
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();

        for i in ["0", "1"] {
            assert!(
                args.contains(&format!("-c:a:{i}")) && args.contains(&"copy".to_owned()),
                "variant {i} must copy the audio stream, got: {args:?}"
            );
        }
        assert!(
            !args.iter().any(|a| a.starts_with("-b:a:")),
            "no per-variant audio bitrate for a copy stream: {args:?}"
        );
    }

    #[test]
    fn build_hls_command_reencode_keeps_the_aac_bitrate() {
        // The non-passthrough path is unchanged: per-variant AAC encoder +
        // 128k bitrate (the pre-WI-6 command shape).
        let args: Vec<String> = build_hls_command(
            Path::new("/media/in.mkv"),
            Path::new("/cache/sess"),
            &RENDITION_LADDER[0..1],
            &crate::hardware::LadderEncoder::software(),
            HlsAudioMode::Reencode("aac"),
            0.0,
            None,
            "[0:v]split=1[v0];[v0]scale=1920:1080[v0out]",
        )
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();

        assert!(args.contains(&"-c:a:0".to_owned()) && args.contains(&"aac".to_owned()));
        assert!(args.contains(&"-b:a:0".to_owned()) && args.contains(&"128k".to_owned()));
        assert!(
            !args.contains(&"copy".to_owned()),
            "no copy for a re-encode"
        );
    }

    #[test]
    fn build_hls_command_caps_reencode_channels_at_6_for_atmos_sources() {
        // Issue 20: ADTS (AAC-in-TS) can't carry >7 channel configurations —
        // a 5.1.2/7.1.4 source (8ch) killed every ladder stage with
        // "channelConfiguration > 7 is not supported in ADTS". The re-encode
        // must downmix to 6ch (5.1) when the probe reports >6 channels.
        let over_cap: Vec<String> = build_hls_command(
            Path::new("/media/in.mkv"),
            Path::new("/cache/sess"),
            &RENDITION_LADDER[0..2],
            &crate::hardware::LadderEncoder::software(),
            HlsAudioMode::Reencode("aac"),
            0.0,
            Some(8),
            "[0:v]split=2[v0][v1];[v0]scale=1920:1080[v0out];[v1]scale=1280:720[v1out]",
        )
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();

        for i in ["0", "1"] {
            assert!(
                over_cap.contains(&format!("-ac:a:{i}")) && over_cap.contains(&"6".to_owned()),
                "variant {i} must cap channels at 6 for an 8ch source: {over_cap:?}"
            );
        }

        // 5.1 (6ch) and stereo (2ch) sources pass through untouched — `-ac 6`
        // on a smaller source would UP-mix, which is why the cap is
        // data-driven.
        for channels in [Some(6), Some(2), None] {
            let args: Vec<String> = build_hls_command(
                Path::new("/media/in.mkv"),
                Path::new("/cache/sess"),
                &RENDITION_LADDER[0..1],
                &crate::hardware::LadderEncoder::software(),
                HlsAudioMode::Reencode("aac"),
                0.0,
                channels,
                "[0:v]split=1[v0];[v0]scale=1920:1080[v0out]",
            )
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
            assert!(
                !args.iter().any(|a| a.starts_with("-ac:")),
                "no channel cap for {channels:?} channels: {args:?}"
            );
        }

        // Passthrough (`-c:a copy`) carries the bitstream verbatim — never capped.
        let passthrough: Vec<String> = build_hls_command(
            Path::new("/media/in.mkv"),
            Path::new("/cache/sess"),
            &RENDITION_LADDER[0..1],
            &crate::hardware::LadderEncoder::software(),
            HlsAudioMode::Passthrough,
            0.0,
            Some(8),
            "[0:v]split=1[v0];[v0]scale=1920:1080[v0out]",
        )
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
        assert!(
            !passthrough.iter().any(|a| a.starts_with("-ac:")),
            "passthrough is never channel-capped: {passthrough:?}"
        );
    }

    #[test]
    fn build_hls_command_normalizes_6ch_reencode_to_standard_5_1() {
        // Issue 21: ac3/eac3 decode to `5.1(side)` (SL/SR), which the native
        // AAC encoder can't express as a standard ADTS channel config — it
        // emits a PCE (channel_configuration=0) that hls.js can't parse,
        // failing every segment with `CHUNK_DEMUXER_ERROR_APPEND_FAILED`
        // (Dreamcatcher/1408: two loading states, then playback failed). A
        // 6ch re-encode must carry `aformat=channel_layouts=5.1` — a pure
        // reorder for 5.1(side), a no-op for standard 5.1.
        let six_ch: Vec<String> = build_hls_command(
            Path::new("/media/in.mkv"),
            Path::new("/cache/sess"),
            &RENDITION_LADDER[0..2],
            &crate::hardware::LadderEncoder::software(),
            HlsAudioMode::Reencode("aac"),
            0.0,
            Some(6),
            "[0:v]split=2[v0][v1];[v0]scale=1920:1080[v0out];[v1]scale=1280:720[v1out]",
        )
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();

        for i in ["0", "1"] {
            assert!(
                six_ch.contains(&format!("-filter:a:{i}"))
                    && six_ch.contains(&"aformat=channel_layouts=5.1".to_owned()),
                "variant {i} must normalize a 6ch re-encode to standard 5.1: {six_ch:?}"
            );
            assert!(
                !(six_ch.contains(&format!("-ac:a:{i}")) && six_ch.contains(&"6".to_owned())),
                "a 6ch source must not get the >6 downmix cap: {six_ch:?}"
            );
        }

        // Stereo (2ch) has a standard config — no layout filter, no up-mix.
        let stereo: Vec<String> = build_hls_command(
            Path::new("/media/in.mkv"),
            Path::new("/cache/sess"),
            &RENDITION_LADDER[0..1],
            &crate::hardware::LadderEncoder::software(),
            HlsAudioMode::Reencode("aac"),
            0.0,
            Some(2),
            "[0:v]split=1[v0];[v0]scale=1920:1080[v0out]",
        )
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
        assert!(
            !stereo.iter().any(|a| a.starts_with("-filter:a")),
            "stereo must not carry a layout filter: {stereo:?}"
        );
    }

    #[test]
    fn vaapi_decodable_codec_set_covers_vaapi_sources_and_excludes_mpeg4() {
        // Issue 19: the GPU ladder is only possible for VAAPI-decodable
        // sources — mpeg4 ASP (`No support for codec mpeg4 profile 15`) can't
        // feed `scale_vaapi` and must start on the CPU chain.
        for codec in ["h264", "HEVC", "vp9", "av1", "mpeg2video", "vc1"] {
            assert!(
                vaapi_decodable_codec(Some(codec)),
                "{codec} should be VAAPI-decodable"
            );
        }
        assert!(!vaapi_decodable_codec(Some("mpeg4")));
        assert!(!vaapi_decodable_codec(Some("vp6")));
        assert!(
            !vaapi_decodable_codec(None),
            "unprobed sources can't use the gpu ladder"
        );
    }

    #[test]
    fn resolve_session_encoder_drops_decode_hwaccel_for_av1_without_hw_decode() {
        // Issue 19 follow-up (refined 2026-08-30): on a device that can't
        // hw-decode AV1 (VCN-2), the CPU chain's `-hwaccel vaapi`
        // auto-download decode does NOT fall back to dav1d — ffmpeg's vaapi
        // AV1 decoder fails to init ("No support for codec av1 profile 0")
        // and the session dies with zero frames. AV1 must decode in pure
        // software (no decode hwaccel) while keeping the h264_vaapi encoder.
        use crate::hardware::{LadderEncoder, LadderEncoderMechanism, OutputCodec};
        let vaapi_h264 = LadderEncoder {
            codec: OutputCodec::H264,
            mechanism: LadderEncoderMechanism::Vaapi,
            name: "h264_vaapi",
            flags: Vec::new(),
            input_flags: vec!["-vaapi_device".into(), "/dev/dri/renderD128".into()],
            decode_hw: true,
            gpu_ladder: true,
        };

        // Device CAN hw-decode AV1: GPU ladder stays, decode hwaccel stays.
        let enc = resolve_session_encoder(vaapi_h264.clone(), Some("av1"), true);
        assert!(
            enc.uses_gpu_ladder() && enc.hw_decode_enabled(),
            "capable device keeps the AV1 GPU ladder + hw decode"
        );

        // Device CANNOT hw-decode AV1: CPU chain AND no decode hwaccel
        // (pure dav1d) — the encoder itself stays h264_vaapi.
        let enc = resolve_session_encoder(vaapi_h264.clone(), Some("av1"), false);
        assert!(
            !enc.uses_gpu_ladder(),
            "no GPU ladder without AV1 hw decode"
        );
        assert!(
            !enc.hw_decode_enabled(),
            "AV1 decode must be pure software (dav1d)"
        );
        assert!(
            enc.decode_flags().is_empty(),
            "no -hwaccel in the decode flags for AV1: {:?}",
            enc.decode_flags()
        );
        assert_eq!(
            enc.name, "h264_vaapi",
            "the encoder stays hardware (dav1d -> hwupload -> h264_vaapi)"
        );

        // Non-AV1 codecs keep hw decode (h264/hevc decode fine on VCN-2).
        let enc = resolve_session_encoder(vaapi_h264, Some("hevc"), false);
        assert!(
            enc.hw_decode_enabled(),
            "hevc keeps hw decode regardless of the av1 probe"
        );
    }

    #[test]
    fn session_fallbacks_use_dav1d_for_av1_cpu_chain() {
        // Issue 19 follow-up (test-drive 6): the boot probe's synthetic clip
        // surface-decodes even on VCN-2, but REAL AV1 files are refused by
        // the vaapi decoder — so the CPU-chain fallback for AV1 must drop
        // decode hwaccel (dav1d + h264_vaapi) or the session limps to pure
        // software (libx264, no HW encoder).
        use crate::hardware::{LadderEncoder, LadderEncoderMechanism, OutputCodec};
        let vaapi_h264 = LadderEncoder {
            codec: OutputCodec::H264,
            mechanism: LadderEncoderMechanism::Vaapi,
            name: "h264_vaapi",
            flags: Vec::new(),
            input_flags: vec!["-vaapi_device".into(), "/dev/dri/renderD128".into()],
            decode_hw: true,
            gpu_ladder: true,
        };

        // AV1: CPU-chain fallback decodes in software (dav1d), keeps h264_vaapi.
        let fb = session_fallbacks(&vaapi_h264, Some("av1"), "libx264");
        assert_eq!(fb.len(), 2, "CPU chain + software");
        assert_eq!(fb[0].name, "h264_vaapi");
        assert!(
            !fb[0].hw_decode_enabled(),
            "AV1 CPU-chain fallback must decode via dav1d"
        );
        assert_eq!(fb[1].name, "libx264");

        // HEVC: CPU-chain fallback keeps hw decode (h264/hevc decode fine).
        let fb = session_fallbacks(&vaapi_h264, Some("hevc"), "libx264");
        assert!(
            fb[0].hw_decode_enabled(),
            "hevc CPU-chain fallback keeps hw decode"
        );

        // Software encoder: no ladder, same name → empty chain (skip the loop).
        let sw = LadderEncoder::software();
        assert!(session_fallbacks(&sw, Some("h264"), "libx264").is_empty());
    }

    #[test]
    fn audio_mode_for_whitelists_ac3_and_eac3_only() {
        let whitelist = vec!["ac3".to_owned(), "eac3".to_owned()];

        assert_eq!(
            audio_mode_for(Some("ac3"), &whitelist, "aac"),
            HlsAudioMode::Passthrough,
            "ac3 is whitelisted"
        );
        assert_eq!(
            audio_mode_for(Some("EAC3"), &whitelist, "aac"),
            HlsAudioMode::Passthrough,
            "the whitelist match is case-insensitive"
        );
        assert_eq!(
            audio_mode_for(Some("dts"), &whitelist, "aac"),
            HlsAudioMode::Reencode("aac"),
            "dts stays AAC (no browser MSE support)"
        );
        assert_eq!(
            audio_mode_for(Some("truehd"), &whitelist, "aac"),
            HlsAudioMode::Reencode("aac"),
            "truehd stays AAC (can't mux to TS)"
        );
        assert_eq!(
            audio_mode_for(Some("aac"), &whitelist, "aac"),
            HlsAudioMode::Reencode("aac"),
            "an already-AAC source needs no passthrough"
        );
        assert_eq!(
            audio_mode_for(None, &whitelist, "aac"),
            HlsAudioMode::Reencode("aac"),
            "an unprobed source keeps the safe AAC re-encode"
        );
        assert_eq!(
            audio_mode_for(Some("ac3"), &Vec::<String>::new(), "aac"),
            HlsAudioMode::Reencode("aac"),
            "an empty whitelist disables passthrough"
        );
    }

    #[test]
    fn build_hls_command_anchors_relative_dash_prefixed_input() {
        // A library path starting with `-` must not be parsed as an ffmpeg
        // option — the `./` anchor makes it an explicit input path.
        let args: Vec<String> = build_hls_command(
            Path::new("-media/movies/in.mkv"),
            Path::new("/cache/sess"),
            &RENDITION_LADDER[0..1],
            &crate::hardware::LadderEncoder::software(),
            HlsAudioMode::Reencode("aac"),
            0.0,
            None,
            "[0:v]split=1[v0];[v0]scale=1920:1080[v0out]",
        )
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();

        let i = args.iter().position(|a| a == "-i").expect("-i present");
        assert_eq!(args[i + 1], "./-media/movies/in.mkv");
    }

    #[test]
    fn build_hls_command_seeks_input_when_started_mid_stream() {
        let args: Vec<String> = build_hls_command(
            Path::new("/media/in.mkv"),
            Path::new("/cache/sess"),
            &RENDITION_LADDER[0..1],
            &crate::hardware::LadderEncoder::software(),
            HlsAudioMode::Reencode("aac"),
            4440.0,
            None,
            "[0:v]split=1[v0];[0:v]scale=1920:1080[v0out]",
        )
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();

        // `-ss` must appear before `-i` (fast input seek) and carry the
        // requested start position.
        let ss_index = args.iter().position(|a| a == "-ss").expect("-ss present");
        assert_eq!(args[ss_index + 1], "4440.000");
        let i_index = args.iter().position(|a| a == "-i").expect("-i present");
        assert!(ss_index < i_index, "-ss must precede -i");
    }

    #[test]
    fn build_hls_command_forces_yuv420p_pixel_format() {
        // Force 8-bit 4:2:0 on every video output — h264_nvenc requires it
        // (its `CreateInputBuffer` fails `invalid param` on high-bit-depth /
        // unusual source formats) and it keeps the libx264 fallback and every
        // HLS player non-black.
        let args: Vec<String> = build_hls_command(
            Path::new("/media/in.mkv"),
            Path::new("/cache/sess"),
            &RENDITION_LADDER[0..2],
            &crate::hardware::LadderEncoder::software(),
            HlsAudioMode::Reencode("aac"),
            0.0,
            None,
            "[0:v]split=2[v0][v1];[v0]scale=1920:1080[v0out];[v1]scale=1280:720[v1out]",
        )
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();

        assert_eq!(
            args[args
                .iter()
                .position(|a| a == "-pix_fmt:v:0")
                .expect("-pix_fmt:v:0 present")
                + 1],
            "yuv420p"
        );
        assert_eq!(
            args[args
                .iter()
                .position(|a| a == "-pix_fmt:v:1")
                .expect("-pix_fmt:v:1 present")
                + 1],
            "yuv420p"
        );
        // Software libx264 keeps its x264-targeted GOP flags. The `v:` prefix
        // is load-bearing: a bare numeric specifier would resolve to an audio
        // stream (maps interleave video/audio) and ffmpeg would drop it.
        assert!(args.iter().any(|a| a == "-flags:v:0"), "libx264 gets +cgop");
        assert!(
            args.iter().any(|a| a == "-keyint_min:v:1"),
            "libx264 gets -keyint_min"
        );
    }

    #[test]
    fn build_hls_command_names_variants_after_tier_labels() {
        // The `-var_stream_map` must name each variant after its tier so that
        // ffmpeg's `%v` expands to `1080p`/`720p` (matching the code-created
        // tier dirs). A numeric map (`v:0,a:0`) puts playlists in `0/1` and the
        // player's 720p/480p quality switch 404s.
        let args: Vec<String> = build_hls_command(
            Path::new("/media/in.mkv"),
            Path::new("/cache/sess"),
            &RENDITION_LADDER[0..2],
            &crate::hardware::LadderEncoder::software(),
            HlsAudioMode::Reencode("aac"),
            0.0,
            None,
            "[0:v]split=2[v0][v1];[v0]scale=1920:1080[v0out];[v1]scale=1280:720[v1out]",
        )
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();

        let vmap_idx = args
            .iter()
            .position(|a| a == "-var_stream_map")
            .expect("-var_stream_map present");
        let vmap = &args[vmap_idx + 1];
        assert_eq!(vmap, "v:0,a:0,name:1080p v:1,a:1,name:720p");
        assert!(vmap.contains("name:1080p"), "1020p variant named");
        assert!(vmap.contains("name:720p"), "720p variant named");

        // The playlist path pattern uses %v, which now resolves to the name.
        let pl_idx = args.len() - 1;
        assert!(args[pl_idx].ends_with("/%v/playlist.m3u8"));
    }

    #[test]
    fn build_hls_command_omits_x264_only_flags_for_hardware_encoder() {
        // `-keyint_min` and `-flags:+cgop` are x264-only and not part of the
        // h264_nvenc option set — passing them makes NVENC's ValidateSettings
        // reject the config (`CreateInputBuffer failed: invalid param (8)`),
        // so the machinery that caused the init probe to pass while the real
        // session fell back to software must never reach the NVENC path.
        let enc = crate::hardware::LadderEncoder {
            codec: crate::hardware::OutputCodec::H264,
            mechanism: crate::hardware::LadderEncoderMechanism::Nvenc,
            name: "h264_nvenc",
            flags: vec!["-gpu".to_string(), "0".to_string()],
            input_flags: Vec::new(),
            decode_hw: true,
            gpu_ladder: false,
        };
        let args: Vec<String> = build_hls_command(
            Path::new("/media/in.mkv"),
            Path::new("/cache/sess"),
            &RENDITION_LADDER[0..2],
            &enc,
            HlsAudioMode::Reencode("aac"),
            0.0,
            None,
            "[0:v]split=2[v0][v1];[v0]scale=1920:1080[v0out];[v1]scale=1280:720[v1out]",
        )
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();

        assert!(
            !args
                .iter()
                .any(|a| a.ends_with("-flags:v:0") || a.ends_with("-flags:v:1")),
            "NVENC must not receive -flags:+cgop"
        );
        assert!(
            !args
                .iter()
                .any(|a| a.ends_with("-keyint_min:v:0") || a.ends_with("-keyint_min:v:1")),
            "NVENC must not receive -keyint_min"
        );
        assert_eq!(
            args[args
                .iter()
                .position(|a| a == "-g:v:0")
                .expect("-g:v:0 present")
                + 1],
            "48",
            "NVENC still gets the GOP for clean HLS seeking"
        );
    }

    #[test]
    fn build_hls_command_uses_x265_preset_and_gop_flags() {
        // WI-7: libx265 shares libx264's preset + GOP vocabulary (verified
        // against ffmpeg 8/9) — `-preset:v veryfast`, `-keyint_min`, and
        // closed GOPs must all be present for the software HEVC ladder.
        let enc = crate::hardware::LadderEncoder {
            codec: crate::hardware::OutputCodec::Hevc,
            mechanism: crate::hardware::LadderEncoderMechanism::Software,
            name: "libx265",
            flags: Vec::new(),
            input_flags: Vec::new(),
            decode_hw: false,
            gpu_ladder: false,
        };
        let args: Vec<String> = build_hls_command(
            Path::new("/media/in.mkv"),
            Path::new("/cache/sess"),
            &RENDITION_LADDER[0..2],
            &enc,
            HlsAudioMode::Reencode("aac"),
            0.0,
            None,
            "[0:v]split=2[v0][v1];[v0]scale=1920:1080[v0out];[v1]scale=1280:720[v1out]",
        )
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();

        assert!(
            args.iter().any(|a| a == "-preset:v"),
            "libx265 gets the fast preset"
        );
        assert_eq!(
            args[args.iter().position(|a| a == "-preset:v").unwrap() + 1],
            "veryfast"
        );
        assert!(args.iter().any(|a| a == "-flags:v:0"), "libx265 gets +cgop");
        assert!(
            args.iter().any(|a| a == "-keyint_min:v:1"),
            "libx265 gets -keyint_min"
        );
    }

    #[test]
    fn build_hls_command_uses_av1_cpu_used_without_x264_gop_flags() {
        // WI-7: libaom-av1 has no `-preset` or `-keyint_min`/`-flags:+cgop`
        // vocabulary (verified against ffmpeg 8/9 — it ignores unknown
        // options, so we must NOT emit them) — it gets `-cpu-used:v 8` and
        // the generic `-g` only.
        let enc = crate::hardware::LadderEncoder {
            codec: crate::hardware::OutputCodec::Av1,
            mechanism: crate::hardware::LadderEncoderMechanism::Software,
            name: "libaom-av1",
            flags: Vec::new(),
            input_flags: Vec::new(),
            decode_hw: false,
            gpu_ladder: false,
        };
        let args: Vec<String> = build_hls_command(
            Path::new("/media/in.mkv"),
            Path::new("/cache/sess"),
            &RENDITION_LADDER[0..2],
            &enc,
            HlsAudioMode::Reencode("aac"),
            0.0,
            None,
            "[0:v]split=2[v0][v1];[v0]scale=1920:1080[v0out];[v1]scale=1280:720[v1out]",
        )
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();

        assert!(
            args.iter().any(|a| a == "-cpu-used:v"),
            "libaom-av1 gets the speed knob"
        );
        assert_eq!(
            args[args.iter().position(|a| a == "-cpu-used:v").unwrap() + 1],
            "8"
        );
        assert!(
            !args.iter().any(|a| a == "-preset:v"),
            "libaom-av1 must not receive -preset"
        );
        assert!(
            !args
                .iter()
                .any(|a| a.ends_with("-flags:v:0") || a.ends_with("-flags:v:1")),
            "libaom-av1 must not receive -flags:+cgop"
        );
        assert!(
            !args
                .iter()
                .any(|a| a.ends_with("-keyint_min:v:0") || a.ends_with("-keyint_min:v:1")),
            "libaom-av1 must not receive -keyint_min"
        );
        assert!(
            args.iter().any(|a| a == "-g:v:0"),
            "libaom-av1 still gets the generic GOP"
        );
    }

    #[test]
    fn build_hls_command_places_vaapi_device_before_input_and_uploads() {
        // h264_vaapi only consumes VAAPI hardware surfaces, so the device
        // flag must precede `-i` (device init) and the ladder's CPU-side
        // frames must be uploaded via `format=nv12,hwupload` in the graph.
        let enc = crate::hardware::LadderEncoder {
            codec: crate::hardware::OutputCodec::H264,
            mechanism: crate::hardware::LadderEncoderMechanism::Vaapi,
            name: "h264_vaapi",
            flags: Vec::new(),
            input_flags: vec!["-vaapi_device".into(), "/dev/dri/renderD128".into()],
            decode_hw: true,
            gpu_ladder: false,
        };
        let args: Vec<String> = build_hls_command(
            Path::new("/media/in.mkv"),
            Path::new("/cache/sess"),
            &RENDITION_LADDER[0..1],
            &enc,
            HlsAudioMode::Reencode("aac"),
            0.0,
            None,
            "[0:v]split=1[v0];[v0]scale=1920:1080,format=yuv420p[v0out]",
        )
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();

        // -vaapi_device must appear before -i.
        let input_pos = args.iter().position(|a| a == "-i").expect("-i present");
        let dev_pos = args
            .iter()
            .position(|a| a == "/dev/dri/renderD128")
            .expect("device path present");
        assert!(
            dev_pos < input_pos,
            "-vaapi_device precedes -i (got dev at {dev_pos}, -i at {input_pos})"
        );
        // The device flag's keyword immediately precedes the path.
        assert_eq!(
            args[dev_pos - 1],
            "-vaapi_device",
            "device path is paired with -vaapi_device"
        );
        // No `-pix_fmt` is emitted for VAAPI (the graph's hwupload owns the
        // format; a separate -pix_fmt would fight it).
        assert!(
            !args.iter().any(|a| a.starts_with("-pix_fmt")),
            "VAAPI must not emit per-output -pix_fmt"
        );
        // The CPU->GPU upload suffix is applied by the tier-chain builder
        // (start_hls_transcode) via `LadderEncoder::filter_suffix`; that wiring
        // is pinned separately in hardware.rs.
    }

    #[test]
    fn tier_filter_chain_full_gpu_ladder_uses_scale_vaapi_without_upload() {
        // Fix F: the GPU ladder's per-tier chain is `scale_vaapi` (no CPU
        // scale/pad/format, no hwupload) — frames never leave the GPU.
        let enc = crate::hardware::LadderEncoder {
            codec: crate::hardware::OutputCodec::H264,
            mechanism: crate::hardware::LadderEncoderMechanism::Vaapi,
            name: "h264_vaapi",
            flags: Vec::new(),
            input_flags: vec!["-vaapi_device".into(), "/dev/dri/renderD128".into()],
            decode_hw: true,
            gpu_ladder: true,
        };
        let chain = tier_filter_chain(0, &RENDITION_LADDER[0], &enc);
        assert!(
            chain.starts_with(
                "[v0]scale_vaapi=w=1920:h=1080:force_original_aspect_ratio=decrease:format=nv12"
            ),
            "gpu ladder must use scale_vaapi with an explicit nv12 conversion (Issue 19): {chain}"
        );
        assert!(
            !chain.contains("hwupload") && !chain.contains("format=yuv420p"),
            "gpu ladder must not upload or force a CPU format: {chain}"
        );

        // The CPU chain (same encoder, ladder off) keeps the classic shape.
        let cpu = tier_filter_chain(0, &RENDITION_LADDER[0], &enc.without_gpu_ladder());
        assert!(
            cpu.contains("scale=1920:1080") && cpu.contains("format=yuv420p"),
            "cpu chain keeps scale/pad/format: {cpu}"
        );
    }

    #[test]
    fn build_hls_command_full_gpu_ladder_emits_vaapi_output_before_input() {
        // Fix F: the full-GPU ladder adds `-hwaccel_output_format vaapi`
        // before `-i` so decoded frames stay on the GPU.
        let enc = crate::hardware::LadderEncoder {
            codec: crate::hardware::OutputCodec::H264,
            mechanism: crate::hardware::LadderEncoderMechanism::Vaapi,
            name: "h264_vaapi",
            flags: Vec::new(),
            input_flags: vec!["-vaapi_device".into(), "/dev/dri/renderD128".into()],
            decode_hw: true,
            gpu_ladder: true,
        };
        let args: Vec<String> = build_hls_command(
            Path::new("/media/in.mkv"),
            Path::new("/cache/sess"),
            &RENDITION_LADDER[0..1],
            &enc,
            HlsAudioMode::Reencode("aac"),
            0.0,
            None,
            "[0:v]split=1[v0];[v0]scale_vaapi=w=1920:h=1080:force_original_aspect_ratio=decrease:format=nv12[v0out]",
        )
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();

        let input_pos = args.iter().position(|a| a == "-i").expect("-i present");
        let ofmt_pos = args
            .iter()
            .position(|a| a == "-hwaccel_output_format")
            .expect("-hwaccel_output_format present");
        assert!(ofmt_pos < input_pos, "-hwaccel_output_format precedes -i");
        assert_eq!(args[ofmt_pos + 1], "vaapi");

        // The CPU-chain encoder (ladder off) must NOT emit the flag.
        let cpu_args: Vec<String> = build_hls_command(
            Path::new("/media/in.mkv"),
            Path::new("/cache/sess"),
            &RENDITION_LADDER[0..1],
            &enc.without_gpu_ladder(),
            HlsAudioMode::Reencode("aac"),
            0.0,
            None,
            "[0:v]split=1[v0];[v0]scale=1920:1080[v0out]",
        )
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
        assert!(
            !cpu_args.contains(&"-hwaccel_output_format".to_string()),
            "cpu chain keeps auto-download decode"
        );
    }

    #[test]
    fn build_hls_command_emits_hwaccel_decode_before_input_for_hardware() {
        //  a hardware encoder also decodes the source on the GPU —
        // `-hwaccel <mech>` must precede `-i` (decode flags are global/input
        // options), before the device-init flags.
        let enc = crate::hardware::LadderEncoder {
            codec: crate::hardware::OutputCodec::H264,
            mechanism: crate::hardware::LadderEncoderMechanism::Vaapi,
            name: "h264_vaapi",
            flags: Vec::new(),
            input_flags: vec!["-vaapi_device".into(), "/dev/dri/renderD128".into()],
            decode_hw: true,
            gpu_ladder: false,
        };
        let args: Vec<String> = build_hls_command(
            Path::new("/media/in.mkv"),
            Path::new("/cache/sess"),
            &RENDITION_LADDER[0..1],
            &enc,
            HlsAudioMode::Reencode("aac"),
            0.0,
            None,
            "[0:v]split=1[v0];[v0]scale=1920:1080[v0out]",
        )
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();

        let input_pos = args.iter().position(|a| a == "-i").expect("-i present");
        let hw_pos = args
            .iter()
            .position(|a| a == "-hwaccel")
            .expect("-hwaccel present");
        let va_pos = args
            .iter()
            .position(|a| a == "-vaapi_device")
            .expect("-vaapi_device present");
        assert!(hw_pos < input_pos, "-hwaccel precedes -i");
        assert_eq!(args[hw_pos + 1], "vaapi", "VAAPI decode mechanism");
        assert!(hw_pos < va_pos, "-hwaccel precedes the device-init flags");
    }

    #[test]
    fn build_hls_command_omits_hwaccel_for_software_or_disabled_decode() {
        // Software encoder: no -hwaccel at all.
        let sw = crate::hardware::LadderEncoder::software();
        let args: Vec<String> = build_hls_command(
            Path::new("/media/in.mkv"),
            Path::new("/cache/sess"),
            &RENDITION_LADDER[0..1],
            &sw,
            HlsAudioMode::Reencode("aac"),
            0.0,
            None,
            "[0:v]split=1[v0];[v0]scale=1920:1080[v0out]",
        )
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
        assert!(
            !args.iter().any(|a| a == "-hwaccel"),
            "software encode must not emit -hwaccel"
        );

        // Hardware encoder whose startup decode probe FAILED (decode_hw=false):
        // keep the encoder, drop the decode flag.
        let probe_failed = crate::hardware::LadderEncoder {
            codec: crate::hardware::OutputCodec::H264,
            mechanism: crate::hardware::LadderEncoderMechanism::Vaapi,
            name: "h264_vaapi",
            flags: Vec::new(),
            input_flags: vec!["-vaapi_device".into(), "/dev/dri/renderD128".into()],
            decode_hw: false,
            gpu_ladder: false,
        };
        let args: Vec<String> = build_hls_command(
            Path::new("/media/in.mkv"),
            Path::new("/cache/sess"),
            &RENDITION_LADDER[0..1],
            &probe_failed,
            HlsAudioMode::Reencode("aac"),
            0.0,
            None,
            "[0:v]split=1[v0];[v0]scale=1920:1080[v0out]",
        )
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
        assert!(
            !args.iter().any(|a| a == "-hwaccel"),
            "failed decode probe must drop -hwaccel but keep h264_vaapi"
        );
        assert!(
            args.iter().any(|a| a == "h264_vaapi"),
            "the hardware encoder survives a failed decode probe"
        );
    }

    /// Generate a short h264+aac test input. Returns `None` when ffmpeg is
    /// absent or generation fails (test skipped, same policy as the
    /// integration test above).
    async fn generate_test_input(
        tmp: &std::path::Path,
        seconds: u32,
    ) -> Option<std::path::PathBuf> {
        let has_ffmpeg = tokio::process::Command::new("ffmpeg")
            .arg("-version")
            .output()
            .await
            .map(|o| o.status.success())
            .unwrap_or(false);
        if !has_ffmpeg {
            eprintln!("skipping HLS test: ffmpeg not found");
            return None;
        }
        let input = tmp.join("test_input.mp4");
        let mut args = vec![
            "-f".to_string(),
            "lavfi".to_string(),
            "-i".to_string(),
            format!("testsrc=duration={seconds}:size=640x480:rate=30"),
            "-f".to_string(),
            "lavfi".to_string(),
            "-i".to_string(),
            format!("sine=frequency=440:duration={seconds}"),
            "-c:v".to_string(),
            "libx264".to_string(),
            "-c:a".to_string(),
            "aac".to_string(),
            "-t".to_string(),
            seconds.to_string(),
            "-y".to_string(),
        ];
        args.push(input.to_string_lossy().into_owned());
        let status = tokio::process::Command::new("ffmpeg")
            .args(args)
            .status()
            .await
            .expect("failed to spawn ffmpeg for test input");
        status.success().then_some(input)
    }

    #[test]
    fn should_fallback_on_fast_exit_only_for_non_zero_exits() {
        // The ladder cascade runs ONLY on a non-zero fast exit (a genuine
        // startup failure). A CLEAN exit — master written (a completed
        // tail-anchored session) or not (the dead-anchor shape: nothing to
        // encode) — stays on its stage: cascading it would respawn every
        // fallback at the same dead anchor and strand the session on software
        // once the anchor backs off into real content.
        assert!(!should_fallback_on_fast_exit(true));
        assert!(should_fallback_on_fast_exit(false));
    }

    #[tokio::test]
    async fn wait_for_startup_detects_a_fast_failing_encoder() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let Some(input) = generate_test_input(tmp.path(), 2).await else {
            return;
        };

        let output_dir = tmp.path().join("hls_bad_encoder");
        tokio::fs::create_dir_all(&output_dir).await.unwrap();
        let tiers = active_tiers(480);

        // An encoder that exists nowhere deterministically fails at startup
        // on every machine — the same shape as a container whose NVENC is
        // listed but unusable.
        // A nonexistent encoder name fails fast at spawn, exercising the
        // early-exit fallback path.
        let broken = crate::hardware::LadderEncoder {
            codec: crate::hardware::OutputCodec::H264,
            mechanism: crate::hardware::LadderEncoderMechanism::Software,
            name: "no-such-encoder",
            flags: Vec::new(),
            input_flags: Vec::new(),
            decode_hw: false,
            gpu_ladder: false,
        };
        let tier_owned: Vec<RenditionTier> = tiers.iter().map(|t| (**t).clone()).collect();
        let mut handle = start_hls_transcode(
            &input,
            &output_dir,
            &tier_owned,
            &broken,
            HlsAudioMode::Reencode("aac"),
            0.0,
            None,
        )
        .await
        .expect("HLS transcode should start");

        assert_eq!(
            wait_for_startup(
                &mut handle,
                &output_dir.join("master.m3u8"),
                Duration::from_secs(10)
            )
            .await
            .expect("try_wait"),
            StartupState::Exited,
            "a failing encoder must be detected as an early exit"
        );
        assert_eq!(
            handle.try_wait().expect("try_wait").map(|s| s.success()),
            Some(false),
            "the failed transcode must have exited non-zero"
        );

        // The failure reason is captured and surfaced — this is the
        // diagnostic that makes a broken hardware encoder debuggable.
        let stderr = handle.stderr_tail_settled(Duration::from_secs(2)).await;
        assert!(
            stderr.to_lowercase().contains("no-such-encoder"),
            "stderr tail should name the failing encoder, got: {stderr}"
        );
    }

    /// R1: session teardown stops the producer with a bounded SIGTERM →
    /// SIGKILL and reaps it, instead of leaving the child to `kill_on_drop`.
    #[tokio::test]
    async fn terminate_stops_and_reaps_the_hls_producer() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let child = tokio::process::Command::new("/bin/sh")
            .arg("-c")
            .arg("trap 'exit 0' TERM; while :; do sleep 0.05; done")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .expect("spawn fake ffmpeg");
        let pid = child.id().expect("child pid");
        let mut handle = HlsTranscodeHandle {
            child,
            session_dir: tmp.path().to_path_buf(),
            stderr: Arc::new(tokio::sync::Mutex::new(StderrCapture::default())),
            reaped: false,
        };
        // Give the shell time to install its SIGTERM trap before the stop.
        tokio::time::sleep(Duration::from_millis(100)).await;

        let stopped = handle.terminate(crate::process::DEFAULT_STOP_POLICY).await;
        assert!(
            matches!(stopped, crate::process::ChildStop::Terminated(_)),
            "a cooperative producer exits on SIGTERM: {stopped:?}"
        );
        // SAFETY: signal 0 probes a pid we spawned; no signal is delivered.
        let rc = unsafe { libc::kill(pid as i32, 0) };
        assert_ne!(rc, 0, "the producer must be reaped, not left as a zombie");
    }

    /// The fast path: once the master playlist exists, a still-running
    /// transcode is healthy and must be returned immediately instead of
    /// waiting out the whole startup grace (the 4 s per-session latency).
    #[tokio::test]
    async fn wait_for_startup_returns_ready_as_soon_as_the_master_lands() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let master = tmp.path().join("master.m3u8");
        tokio::fs::write(&master, b"#EXTM3U\n").await.unwrap();

        let child = tokio::process::Command::new("sleep")
            .arg("30")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .expect("spawn sleep");
        let mut handle = HlsTranscodeHandle {
            child,
            session_dir: tmp.path().to_path_buf(),
            stderr: Arc::new(tokio::sync::Mutex::new(StderrCapture::default())),
            reaped: false,
        };

        let started = tokio::time::Instant::now();
        assert_eq!(
            wait_for_startup(&mut handle, &master, Duration::from_secs(10))
                .await
                .expect("try_wait"),
            StartupState::Ready,
            "a written master playlist must be treated as a healthy stage"
        );
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "the ready check must not burn the grace, took {:?}",
            started.elapsed()
        );
        drop(handle);
    }

    /// Alive but slow: no master, no exit → the grace elapses and the caller
    /// falls through to its bounded manifest wait instead of cascading a
    /// fallback for a process that is still running.
    #[tokio::test]
    async fn wait_for_startup_reports_running_after_the_grace() {
        let tmp = tempfile::tempdir().expect("tempdir");

        let child = tokio::process::Command::new("sleep")
            .arg("30")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .expect("spawn sleep");
        let mut handle = HlsTranscodeHandle {
            child,
            session_dir: tmp.path().to_path_buf(),
            stderr: Arc::new(tokio::sync::Mutex::new(StderrCapture::default())),
            reaped: false,
        };

        assert_eq!(
            wait_for_startup(
                &mut handle,
                &tmp.path().join("master.m3u8"),
                Duration::from_millis(300)
            )
            .await
            .expect("try_wait"),
            StartupState::Running,
            "a live process without a master playlist is not a startup failure"
        );
        drop(handle);
    }

    #[tokio::test]
    async fn wait_for_startup_leaves_a_healthy_transcode_alone() {
        let has_ffmpeg = tokio::process::Command::new("ffmpeg")
            .arg("-version")
            .output()
            .await
            .map(|o| o.status.success())
            .unwrap_or(false);
        if !has_ffmpeg {
            eprintln!(
                "skipping wait_for_startup_leaves_a_healthy_transcode_alone: ffmpeg not found"
            );
            return;
        }

        // A real-time-paced lavfi transcode runs for its full duration: unlike
        // a file transcode it cannot outpace the wall clock, so it is still
        // running when the grace expires on any hardware — deterministic where
        // a short file could encode in milliseconds on a fast machine.
        let child = tokio::process::Command::new("ffmpeg")
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-re",
                "-f",
                "lavfi",
                "-i",
                "testsrc=duration=2:size=640x480:rate=30",
                "-f",
                "null",
                "-",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .expect("spawn ffmpeg");
        let mut handle = HlsTranscodeHandle {
            child,
            session_dir: std::path::PathBuf::from("/tmp"),
            stderr: Arc::new(tokio::sync::Mutex::new(StderrCapture::default())),
            reaped: false,
        };

        assert_eq!(
            wait_for_startup(
                &mut handle,
                &std::path::PathBuf::from("/tmp/does-not-exist-master.m3u8"),
                Duration::from_millis(300)
            )
            .await
            .expect("try_wait"),
            StartupState::Running,
            "a running transcode must not be treated as an early exit"
        );
        // Drop kills the child — no dangling process between tests.
        drop(handle);
    }

    #[test]
    fn first_positive_segment_parses_the_referenced_file_only_for_real_extinf() {
        // Junk (`#EXTINF:0`) and discontinuity/comment lines between the
        // entry and its filename must not confuse the parser.
        assert_eq!(
            first_positive_segment("#EXTM3U\n#EXT-X-VERSION:3\n#EXTINF:0.000000,\nseg_000.ts\n"),
            None,
            "EXTINF:0 is junk, not a segment"
        );
        assert_eq!(
            first_positive_segment(
                "#EXTM3U\n#EXTINF:6.000000,\n#EXT-X-DISCONTINUITY\nseg_001.ts\n"
            )
            .as_deref(),
            Some("seg_001.ts"),
            "the filename is the first non-comment line after a real EXTINF"
        );
        assert_eq!(first_positive_segment("#EXTM3U\n#EXT-X-ENDLIST\n"), None);
    }

    #[tokio::test]
    async fn session_has_playable_content_distinguishes_real_segments_from_dead_anchor_junk() {
        // A dead anchor (past the video's last frame) yields at most an
        // `#EXTINF:0` junk segment (or nothing); a real session's playlist
        // carries positive `#EXTINF` durations. The anchor-retry loop keys on
        // this distinction.
        let tmp = tempfile::tempdir().expect("tempdir");
        let tier = tmp.path().join("1080p");
        std::fs::create_dir_all(&tier).unwrap();

        // Nothing written yet → no content.
        assert!(!session_has_playable_content(tmp.path()).await);

        // Junk: `#EXTINF:0.000000` (zero-frame anchor).
        std::fs::write(
            tier.join("playlist.m3u8"),
            "#EXTM3U\n#EXT-X-VERSION:3\n#EXTINF:0.000000,\nseg_000.ts\n",
        )
        .unwrap();
        assert!(
            !session_has_playable_content(tmp.path()).await,
            "EXTINF:0 is not content"
        );

        // A real positive-EXTINF playlist with no probing failure (the segment
        // file is absent, so the probe fails and the playlist verdict stands)
        // → content.
        std::fs::write(
            tier.join("playlist.m3u8"),
            "#EXTM3U\n#EXT-X-VERSION:3\n#EXTINF:6.000000,\nseg_001.ts\n",
        )
        .unwrap();
        assert!(session_has_playable_content(tmp.path()).await);

        // The master playlist at the session root is never mistaken for a tier
        // playlist (it holds no EXTINF lines).
        std::fs::write(
            tmp.path().join("master.m3u8"),
            "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=100,RESOLUTION=1920x1080\n1080p/playlist.m3u8\n",
        )
        .unwrap();
        assert!(session_has_playable_content(tmp.path()).await);
    }

    /// Writes a session dir whose 1080p tier playlist references a real
    /// (positive-EXTINF) `seg_000.ts` — the audio-only/video probes below
    /// decide whether that segment counts as playable.
    fn write_positive_session(session: &Path) {
        let tier = session.join("1080p");
        std::fs::create_dir_all(&tier).unwrap();
        std::fs::write(
            tier.join("playlist.m3u8"),
            "#EXTM3U\n#EXT-X-VERSION:3\n#EXTINF:6.000000,\nseg_000.ts\n",
        )
        .unwrap();
    }

    #[tokio::test]
    async fn session_has_playable_content_rejects_a_positive_extinf_audio_only_tail() {
        // The 13RW-style dead zone: the anchor sits past the video's last
        // frame but the audio track survives, so ffmpeg writes positive-
        // EXTINF segments that are AUDIO ONLY. The playlist says "content" —
        // a client handed such a session never receives a video frame and
        // stalls at loading. The video probe must reject it so the anchor
        // backs off into real video.
        let tmp = tempfile::tempdir().expect("tempdir");
        write_positive_session(tmp.path());
        let fake = crate::test_support::write_fake_ffprobe(tmp.path(), "echo 'audio,48'");
        assert!(
            !session_has_playable_content_with_ffprobe(tmp.path(), &fake).await,
            "an audio-only tail is not playable content"
        );
    }

    #[tokio::test]
    async fn session_has_playable_content_accepts_a_segment_with_real_video() {
        let tmp = tempfile::tempdir().expect("tempdir");
        write_positive_session(tmp.path());
        let fake = crate::test_support::write_fake_ffprobe(
            tmp.path(),
            "echo 'video,41'; echo 'audio,142'",
        );
        assert!(session_has_playable_content_with_ffprobe(tmp.path(), &fake).await);
    }

    #[tokio::test]
    async fn session_has_playable_content_accepts_a_mapped_but_empty_video_stream() {
        // Some ffmpeg builds write the mapped video stream's headers even
        // when the dead anchor produced zero video packets (`nb_read_packets`
        // prints N/A) — the empty stream must not count as playable.
        let tmp = tempfile::tempdir().expect("tempdir");
        write_positive_session(tmp.path());
        let fake = crate::test_support::write_fake_ffprobe(
            tmp.path(),
            "echo 'video,N/A'; echo 'audio,48'",
        );
        assert!(!session_has_playable_content_with_ffprobe(tmp.path(), &fake).await);
    }

    #[tokio::test]
    async fn session_has_playable_content_falls_back_to_the_playlist_when_probing_fails() {
        // ffprobe unavailable/hiccup: a healthy session must not be churned by
        // the retry — the pre-probe (positive-EXTINF) verdict stands.
        let tmp = tempfile::tempdir().expect("tempdir");
        write_positive_session(tmp.path());
        let fake = crate::test_support::write_fake_ffprobe(tmp.path(), "exit 1");
        assert!(session_has_playable_content_with_ffprobe(tmp.path(), &fake).await);
    }
}
