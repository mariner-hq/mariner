//! Trickplay thumbnail sprite generation via ffmpeg.
//!
//! Takes a video file, samples frames at a fixed interval, and composites
//! them into a single JPEG sprite sheet using ffmpeg's `tile` filter. The
//! per-frame manifest (timestamp → grid position) is computed mathematically
//! from the generation parameters — no separate manifest file needed.
//!
//! # Host dependency
//!
//! `ffmpeg` is a required host dependency. The binary is resolved from
//! `PATH` by default; the executable path is injectable for tests.
//!
//! # Command safety
//!
//! Uses `tokio::process::Command` with explicit argument vectors — no shell,
//! no string interpolation. Same command-construction rule as [`crate::probe`],
//! [`crate::subtitles`], and [`crate::transcode`].
//!
//! # Runtime safety
//!
//! `tokio::process::Command` is async, so it never blocks executor threads
//! when called from async contexts.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use thiserror::Error;

/// Source of hot-reloadable trickplay overrides.
///
/// Implemented by the composition root so `mariner-media` never depends on
/// the config store. Looked up on every access, so a hot-reloaded value takes
/// effect on the next generation job without re-creating the runner.
pub trait TrickplayOverrideSource: Send + Sync {
    /// The current override for one `trickplay.*` u32 key, if any.
    fn get_u32(&self, key: &str) -> Option<u32>;
}

/// The ffmpeg binary name resolved from `PATH` by default.
pub const FFMPEG: &str = "ffmpeg";

/// Circuit-breaker state values for `FfmpegTrickplayRunner::degraded`.
const HW_GRADED: u8 = 0;
const HW_DEGRADED: u8 = 1;

/// Default per-generation hwaccel time budget (seconds). The observed
/// AMD/VAAPI outage generates at ~100-200 s vs seconds for software keyframe
/// decode, so 60 s is well clear of a healthy job while still catching the
/// outage class. Overridable via `trickplay.hwaccel_time_budget_secs`.
const DEFAULT_HWACCEL_TIME_BUDGET_SECS: u64 = 60;

/// Default auto-heal grace period (seconds) after a hwaccel degrade before
/// the circuit-breaker re-probes and re-arms even with an unchanged device
/// set (a transient driver/GPU hiccup must not stick the pipeline on
/// software forever). 15 min: long enough that a genuinely broken GPU isn't
/// hammered by a probe every few minutes, short enough that a one-off flake
/// self-heals within a trickplay run. Overridable via
/// `trickplay.hwaccel_recovery_grace_secs`; `0` disables auto-heal.
const DEFAULT_HWACCEL_RECOVERY_GRACE_SECS: u64 = 900;

// ---------------------------------------------------------------------------
// Hardware acceleration
// ---------------------------------------------------------------------------

/// Hardware acceleration mode for trickplay sprite generation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HwAccel {
    /// Software decode (default) — no `-hwaccel` flag.
    None,
    /// NVIDIA CUDA: `-hwaccel cuda`
    Nvenc,
    /// Intel/AMD VAAPI: `-hwaccel vaapi -vaapi_device /dev/dri/renderD{N}`
    Vaapi,
    /// macOS VideoToolbox: `-hwaccel videotoolbox`
    VideoToolbox,
    /// Intel Quick Sync: `-hwaccel qsv`
    Qsv,
    /// Vulkan (cross-platform): `-hwaccel vulkan`
    Vulkan,
    /// V4L2 memory-to-memory (Raspberry Pi / ARM): `-hwaccel v4l2m2m`
    V4L2M2M,
}

impl HwAccel {
    /// Parse from the config string. Unknown values default to None.
    pub fn from_config(hwaccel: &str) -> Self {
        match hwaccel.to_lowercase().as_str() {
            "none" | "" => HwAccel::None,
            "nvenc" | "cuda" | "nvidia" => HwAccel::Nvenc,
            "vaapi" => HwAccel::Vaapi,
            "videotoolbox" => HwAccel::VideoToolbox,
            "qsv" => HwAccel::Qsv,
            "vulkan" => HwAccel::Vulkan,
            "v4l2m2m" => HwAccel::V4L2M2M,
            _ => {
                tracing::warn!("unknown hwaccel '{hwaccel}' — falling back to software decode");
                HwAccel::None
            }
        }
    }

    /// Whether hardware acceleration is active.
    pub fn is_active(&self) -> bool {
        !matches!(self, HwAccel::None)
    }

    /// Probe time cap, shared by the boot probe's encode + decode steps so a
    /// hung GPU/driver can't stall startup (DoS-hardening, mirrors
    /// [`crate::hardware::probe_ladder_encoder`]).
    const PROBE_TIMEOUT: Duration = Duration::from_secs(8);

    /// Validate that the selected hwaccel is available on this machine by
    /// decoding a *real encoded stream*, mirroring the runtime decode path
    /// (demuxer + decoder packet path, where driver DRM-fd failures live).
    ///
    /// Two steps:
    ///   1. **Encode** a tiny H.264 clip from `testsrc` with software
    ///      `libx264`. The static ffmpeg artifact ships `libx264`, so the
    ///      encode side is always available and only produces a source the
    ///      demuxer/decoder can actually decode.
    ///   2. **Decode** that file with the exact hwaccel flags the runtime
    ///      generation uses (`-hwaccel` + `extra_flags(device)` +
    ///      `-skip_frame nokey`), which is where the amdgpu
    ///      `os_same_file_description` error manifests.
    ///
    /// This catches *stable* decode failure (GPU fully broken, driver
    /// mismatch, missing passthrough) at boot and fails the pipeline closed
    /// to software before any item work. Sporadic per-file failures (say, a
    /// driver quirk that only hits certain files) cannot be predicted at boot
    /// — the runtime circuit-breaker in [`FfmpegTrickplayRunner`] handles
    /// those.
    pub async fn validate(&self, ffmpeg: &str, device: u32) -> Result<(), String> {
        if matches!(self, HwAccel::None) {
            return Ok(());
        }
        let hwaccel_flag = self.ffmpeg_flag();

        // Probe BOTH codecs: H.264 (the historical probe) and HEVC Main-10
        // (the library's actual codec — the point of Fix C). A decoder that
        // engages for H.264 but silently falls back on 10-bit HEVC must not
        // let the pipeline claim hardware decode.
        let mut first_error: Option<String> = None;
        for (label, encoded) in [
            ("h264", encode_probe_clip(ffmpeg).await),
            ("hevc", encode_hevc_probe_clip(ffmpeg).await),
        ] {
            let clip = match encoded {
                Ok(clip) => clip,
                Err(e) => {
                    if label == "hevc" {
                        // The HEVC clip is encoded with software `libx265`,
                        // which some static ffmpeg builds don't ship. A
                        // missing encoder is an un-runnable arm, not a
                        // hwaccel failure — skip it and let the H.264
                        // verdict decide.
                        tracing::debug!(
                            codec = label,
                            error = %e,
                            "hevc probe clip encode unavailable; skipping the hevc arm"
                        );
                        continue;
                    }
                    first_error.get_or_insert(e);
                    continue;
                }
            };
            let result = self.decode_probe_clip(ffmpeg, device, &clip, false).await;
            // Async unlink: never block the async runtime on fs IO.
            if let Err(e) = tokio::fs::remove_file(&clip).await {
                tracing::debug!(error = %e, "failed to clean up hwaccel probe clip");
            }
            if let Err(e) = result {
                tracing::debug!(codec = label, error = %e, "hwaccel decode probe failed");
                first_error.get_or_insert(e);
            }
        }

        match first_error {
            Some(stderr) => Err(format!(
                "hwaccel '{}' is not available on this machine: {}",
                hwaccel_flag,
                stderr.trim()
            )),
            None => Ok(()),
        }
    }

    /// Probe whether this device can hardware-decode ONE specific codec,
    /// using the same encode-clip + runtime-hwaccel-flags shape as
    /// [`validate`](Self::validate). Unlike `validate` (whose h264/hevc arms
    /// must ALL pass to claim hardware decode), this is a per-codec capability
    /// question — a device that can't hw-decode AV1 (VCN-2) still gets the
    /// h264/hevc verdict. Consumed by the HLS GPU-ladder gate: a codec the
    /// device can't surface-decode must start on the CPU chain instead of
    /// paying a guaranteed startup failure + fallback (Issue 19 follow-up).
    ///
    /// Returns `Ok()` when nothing is to probe (no mechanism) or the codec
    /// decodes; a failed clip ENCODE (missing software encoder) is treated as
    /// "cannot verify" — an un-runnable arm, conservative-false.
    pub async fn validate_codec(
        &self,
        ffmpeg: &str,
        device: u32,
        codec: &str,
    ) -> Result<(), String> {
        if matches!(self, HwAccel::None) {
            return Ok(());
        }
        let encoded = match codec {
            "h264" => encode_probe_clip(ffmpeg).await,
            "hevc" => encode_hevc_probe_clip(ffmpeg).await,
            "av1" => encode_av1_probe_clip(ffmpeg).await,
            other => return Err(format!("unknown decode-probe codec: {other}")),
        };
        let clip = match encoded {
            Ok(clip) => clip,
            Err(e) => {
                tracing::debug!(codec, error = %e, "probe clip encode unavailable");
                return Err(e);
            }
        };
        let result = self.decode_probe_clip(ffmpeg, device, &clip, true).await;
        // Async unlink: never block the async runtime on fs IO.
        if let Err(e) = tokio::fs::remove_file(&clip).await {
            tracing::debug!(error = %e, "failed to clean up hwaccel probe clip");
        }
        result
    }

    /// Decode the given probe clip with this mechanism's runtime hwaccel
    /// flags. Returns `Ok()` when the decode succeeds, else the trimmed
    /// ffmpeg stderr.
    ///
    /// `hw_output` requests the device-surface shape
    /// (`-hwaccel_output_format vaapi` on VAAPI): the decode must produce
    /// device surfaces, so a codec the device can't surface-decode hard-fails
    /// here instead of silently auto-downloading to CPU. The HLS GPU-ladder
    /// gate ([`validate_codec`](Self::validate_codec)) probes this way — the
    /// auto-download form false-positived for AV1 on VCN-2 (the boot probe
    /// claimed `av1_hw_decode=true` while the real trickplay run then failed
    /// with "hwaccel generation failed"). The boot [`validate`](Self::validate)
    /// keeps the auto-download shape: trickplay's runtime filter chain
    /// consumes CPU-side frames, and h264/hevc pass either way.
    async fn decode_probe_clip(
        &self,
        ffmpeg: &str,
        device: u32,
        clip: &Path,
        hw_output: bool,
    ) -> Result<(), String> {
        let mut args: Vec<String> = Vec::new();
        let hwaccel_flag = self.ffmpeg_flag();
        if !hwaccel_flag.is_empty() {
            args.push("-hwaccel".into());
            args.push(hwaccel_flag.to_owned());
        }
        for flag in &self.extra_flags(device) {
            args.push(flag.clone());
        }
        if hw_output && let Some(fmt) = self.hw_output_format() {
            args.push("-hwaccel_output_format".into());
            args.push(fmt.to_owned());
        }
        // The probe clips are 1 s / 30-frame synthetic sources — there is no
        // keyframe-skip perf win to mirror, and `-skip_frame nokey` is
        // deliberately omitted: the static ffmpeg build decodes ZERO frames
        // for AV1 with it (test-drive 6, NAS-verified), which would falsely
        // fail the per-codec gate on devices that CAN hw-decode AV1.
        args.extend([
            "-i".into(),
            clip.to_string_lossy().into_owned(),
            "-f".into(),
            "null".into(),
            "-".into(),
        ]);
        match self {
            // The engagement marker is verified for VAAPI (ffmpeg 9.0.1's
            // `vaapi_decode.c`); the other mechanisms keep exit-0 semantics
            // until their own markers are verified — the debug loglevel still
            // surfaces their stderr on failure.
            HwAccel::Vaapi => run_decode_probe(ffmpeg, &args, Self::PROBE_TIMEOUT).await,
            _ => run_probe(ffmpeg, &args, Self::PROBE_TIMEOUT).await,
        }
    }

    /// The `-hwaccel_output_format` value that keeps decoded frames on the
    /// device, for mechanisms whose runtime shape is surface decode (VAAPI).
    /// Other mechanisms keep the auto-download probe form until a verified
    /// runtime shape exists.
    fn hw_output_format(&self) -> Option<&str> {
        match self {
            HwAccel::Vaapi => Some("vaapi"),
            _ => None,
        }
    }

    /// The ffmpeg `-hwaccel` flag value.
    fn ffmpeg_flag(&self) -> &str {
        match self {
            HwAccel::None => "",
            HwAccel::Nvenc => "cuda",
            HwAccel::Vaapi => "vaapi",
            HwAccel::VideoToolbox => "videotoolbox",
            HwAccel::Qsv => "qsv",
            HwAccel::Vulkan => "vulkan",
            HwAccel::V4L2M2M => "v4l2m2m",
        }
    }

    /// Additional ffmpeg args needed after `-hwaccel <flag>`.
    ///
    /// Note: we deliberately omit `-hwaccel_output_format` — trickplay's
    /// filter chain (fps, scale, tile) expects CPU-side pixel formats, so
    /// frames must be auto-downloaded after decode. The GPU still offloads
    /// decode, which is the expensive part; filtering a few frames on CPU
    /// is negligible.
    fn extra_flags(&self, device: u32) -> Vec<String> {
        match self {
            HwAccel::None
            | HwAccel::Nvenc
            | HwAccel::VideoToolbox
            | HwAccel::Qsv
            | HwAccel::Vulkan
            | HwAccel::V4L2M2M => vec![],
            HwAccel::Vaapi => vec![
                "-vaapi_device".into(),
                crate::hardware::vaapi_device(device),
            ],
        }
    }
}

// ---------------------------------------------------------------------------
// Boot probe helpers
// ---------------------------------------------------------------------------

/// Encode the tiny H.264 probe clip to a unique temp path, then return it.
///
/// The clip is always encoded with software `libx264` regardless of the
/// mechanism under test — the encode is just source preparation; the hwaccel
/// is applied on decode. Mirrors `crate::hardware::probe_ladder_encoder`.
async fn encode_probe_clip(ffmpeg: &str) -> Result<PathBuf, String> {
    let clip = probe_clip_path();
    let mut args: Vec<String> = vec![
        "-f".into(),
        "lavfi".into(),
        "-i".into(),
        "testsrc=duration=1:size=320x180:rate=30".into(),
        "-frames:v".into(),
        "30".into(),
        "-c:v".into(),
        "libx264".into(),
        "-pix_fmt".into(),
        "yuv420p".into(),
        "-f".into(),
        "mp4".into(),
    ];
    let path_str = clip.to_string_lossy().into_owned();
    args.push(path_str);

    match run_probe(ffmpeg, &args, HwAccel::PROBE_TIMEOUT).await {
        Ok(()) => Ok(clip),
        Err(e) => {
            // A killed/hung encode can leave a partial.mp4 — remove it so a
            // failed boot probe never leaks a stray file in the private dir.
            let _ = tokio::fs::remove_file(&clip).await;
            Err(format!("failed to encode hwaccel probe clip: {e}"))
        }
    }
}

/// Encode the tiny HEVC Main-10 probe clip (10-bit `yuv420p10le` — the
/// library's actual profile), then return it. Mirrors [`encode_probe_clip`]:
/// the encode is software source preparation; the hwaccel is applied on
/// decode.
async fn encode_hevc_probe_clip(ffmpeg: &str) -> Result<PathBuf, String> {
    let clip = probe_clip_path();
    let mut args: Vec<String> = vec![
        "-f".into(),
        "lavfi".into(),
        "-i".into(),
        "testsrc=duration=1:size=320x180:rate=30".into(),
        "-frames:v".into(),
        "30".into(),
        "-c:v".into(),
        "libx265".into(),
        "-pix_fmt".into(),
        "yuv420p10le".into(),
        "-f".into(),
        "mp4".into(),
    ];
    let path_str = clip.to_string_lossy().into_owned();
    args.push(path_str);

    match run_probe(ffmpeg, &args, HwAccel::PROBE_TIMEOUT).await {
        Ok(()) => Ok(clip),
        Err(e) => {
            let _ = tokio::fs::remove_file(&clip).await;
            Err(format!("failed to encode hevc probe clip: {e}"))
        }
    }
}

/// Encode the tiny AV1 probe clip (10-bit `yuv420p10le` via software
/// `libaom-av1` at its fastest `-cpu-used 8`, the artifact's AV1 encode
/// path), then return it. Mirrors [`encode_probe_clip`]: the encode is
/// software source preparation; the hwaccel is applied on decode. Used by the
/// per-codec GPU-ladder capability probe (Issue 19 follow-up).
///
/// The clip is 10-bit because that is the only AV1 content the ladder ever
/// sees: the web client routes >8-bit sources to HLS and 8-bit AV1 direct-
/// plays/remuxes, so an HLS AV1 session is always 10-bit. Probing 8-bit
/// over-claimed on VCN-2 — the device surface-decodes 8-bit AV1 but fails
/// 10-bit (trickplay on Doctor Strange: `hwaccel generation failed`), so
/// `av1_hw_decode=true` wrongly armed the GPU ladder for every 10-bit AV1
/// session, which then paid the startup-failure + fallback penalty.
async fn encode_av1_probe_clip(ffmpeg: &str) -> Result<PathBuf, String> {
    let clip = probe_clip_path();
    let mut args: Vec<String> = vec![
        "-f".into(),
        "lavfi".into(),
        "-i".into(),
        "testsrc=duration=1:size=320x180:rate=30".into(),
        "-frames:v".into(),
        "30".into(),
        "-c:v".into(),
        "libaom-av1".into(),
        "-cpu-used".into(),
        "8".into(),
        "-b:v".into(),
        "500k".into(),
        "-pix_fmt".into(),
        "yuv420p10le".into(),
        "-f".into(),
        "mp4".into(),
    ];
    let path_str = clip.to_string_lossy().into_owned();
    args.push(path_str);

    match run_probe(ffmpeg, &args, HwAccel::PROBE_TIMEOUT).await {
        Ok(()) => Ok(clip),
        Err(e) => {
            let _ = tokio::fs::remove_file(&clip).await;
            Err(format!("failed to encode av1 probe clip: {e}"))
        }
    }
}

/// A unique temp clip path for one boot probe, under a private per-process
/// directory (`0700`) so nothing else on the host can predict or pre-place a
/// symlink at it (closes the local /tmp TOCTOU on the probe write). Never
/// derived from user input — `probe_clip_path` only mixes the pid + a nanos,
/// both server-generated.
/// Monotonic counter so every probe clip filename in this process is unique,
/// even when probe tests run concurrently (the boot probe itself is once, but
/// tests and nested re-probes may race). Eliminates any same-tick filename
/// collision on `SystemTime`.
static PROBE_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn probe_clip_path() -> PathBuf {
    let root = std::env::temp_dir().join(format!("mariner-hwprobe-{}", std::process::id()));
    // Create the private dir (idempotent). Best-effort: if creation fails the
    // probe errors out via the caller anyway.
    let _ = std::fs::create_dir_all(&root);
    // 0700 so only this user can read/write inside — closes the cross-user
    // /tmp TOCTOU where another local user could pre-place a symlink at the
    // probe's output path. Unix-only; elsewhere the umbrella is best-effort.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(perms) = std::fs::metadata(&root).map(|m| m.permissions()) {
            let mut perms = perms;
            perms.set_mode(0o700);
            let _ = std::fs::set_permissions(&root, perms);
        }
    }

    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = PROBE_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    root.join(format!("{nanos}-{seq}.mp4"))
}

/// Run one ffmpeg probe step with a timeout. Returns the trimmed stderr on a
/// non-zero exit (or the spawn/timeout message).
async fn run_probe(ffmpeg: &str, args: &[String], timeout: Duration) -> Result<(), String> {
    let mut cmd = tokio::process::Command::new(ffmpeg);
    cmd.arg("-hide_banner").arg("-loglevel").arg("error");
    cmd.args(args);
    let output = match tokio::time::timeout(timeout, cmd.output()).await {
        Ok(Ok(out)) => out,
        Ok(Err(e)) => return Err(format!("failed to spawn ffmpeg probe: {e}")),
        Err(_) => return Err("ffmpeg probe timed out".to_string()),
    };
    if output.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        Err(stderr.trim().to_string())
    }
}

/// Run a decode probe at `-loglevel debug` and require the hardware-engagement
/// marker.
///
/// An ffmpeg decode probe that exits 0 proves nothing: a refused hardware
/// decode silently falls back to the software decoder and still exits 0. The
/// VAAPI decoder logs `Decode to surface` (AV_LOG_DEBUG) for every frame it
/// actually decodes — its presence is the honest signal (verified against
/// ffmpeg 9.0.1's `libavcodec/vaapi_decode.c`; the marker is VAAPI-specific,
/// which is why `decode_probe_clip` only enforces it for VAAPI).
async fn run_decode_probe(ffmpeg: &str, args: &[String], timeout: Duration) -> Result<(), String> {
    let mut cmd = tokio::process::Command::new(ffmpeg);
    cmd.arg("-hide_banner").arg("-loglevel").arg("debug");
    cmd.args(args);
    let output = match tokio::time::timeout(timeout, cmd.output()).await {
        Ok(Ok(out)) => out,
        Ok(Err(e)) => return Err(format!("failed to spawn ffmpeg probe: {e}")),
        Err(_) => return Err("ffmpeg probe timed out".to_string()),
    };
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !output.status.success() {
        return Err(stderr.trim().to_string());
    }
    if stderr.contains("Decode to surface") {
        Ok(())
    } else {
        Err(
            "decode completed without hardware engagement (no 'Decode to surface' marker) — \
             falling back to software"
                .to_string(),
        )
    }
}

// ---------------------------------------------------------------------------
// Runner abstraction
// ---------------------------------------------------------------------------

/// Generates a trickplay sprite sheet for one video file.
///
/// Abstracted so the trickplay service can be tested without a real `ffmpeg`
/// on `PATH` — the same injection style as metadata providers,
/// [`crate::probe::ProbeRunner`], and [`crate::subtitles::SubtitleRunner`].
/// The default implementation is [`FfmpegTrickplayRunner`].
#[async_trait]
pub trait TrickplayRunner: Send + Sync {
    /// Generate a sprite sheet JPEG from a video file.
    ///
    /// `tile_rows` is the only per-item parameter — it depends on the
    /// item's duration, which varies per file. All other config (interval,
    /// thumb size, columns, quality, threads) is owned by the runner.
    ///
    /// Returns `Ok(true)` if hardware acceleration was used for this
    /// generation, `Ok(false)` if software decode was used (or the runner
    /// is not configured for hwaccel).
    async fn generate_sprite(
        &self,
        input: &Path,
        output_path: &Path,
        tile_rows: u32,
    ) -> Result<bool, TrickplayError>;

    /// Generate a sprite with an explicit probed video codec. The default
    /// implementation is plain [`generate_sprite`](Self::generate_sprite);
    /// [`FfmpegTrickplayRunner`] overrides it to select the video stream
    /// whose codec matches the probe — some files embed a still-image cover
    /// (an MJPEG sprite sheet) as the FIRST video stream, and ffmpeg's
    /// default "best video" selection (highest resolution) picks that over
    /// the real movie track, silently producing an empty sprite.
    async fn generate_sprite_with_codec(
        &self,
        input: &Path,
        output_path: &Path,
        tile_rows: u32,
        _video_codec: Option<&str>,
    ) -> Result<bool, TrickplayError> {
        self.generate_sprite(input, output_path, tile_rows).await
    }

    /// Whether this runner is configured to use hardware acceleration.
    fn uses_hwaccel(&self) -> bool;
}

/// Default [`TrickplayRunner`]: resolves `ffmpeg` from `PATH`.
#[derive(Clone)]
pub struct FfmpegTrickplayRunner {
    ffmpeg: String,
    interval_seconds: u32,
    thumb_width: u32,
    thumb_height: u32,
    tile_columns: u32,
    jpeg_quality: u32,
    ffmpeg_threads: u32,
    filter_threads: u32,
    hwaccel: HwAccel,
    hwaccel_device: u32,
    /// Number of concurrent sprite-generation jobs this runner participates
    /// in (`trickplay.max_concurrent`). Used only to divide available CPU
    /// cores when thread counts are left at auto (0) — prevents N concurrent
    /// software decodes from each spawning a thread per core and thrashing
    /// the host.
    pool_parallelism: usize,
    /// Source of hot-reloadable overrides — when present, the hot
    /// `trickplay.*` overrides are read for every generation job. Injected by
    /// the composition root so media stays free of the config store.
    overrides: Option<std::sync::Arc<dyn TrickplayOverrideSource>>,
    /// Shared circuit-breaker state: `HW_GRADED` / `HW_DEGRADED`. Set once a
    /// hwaccel job fails (or is pathologically slow) so every subsequent item
    /// skips the hwaccel attempt and goes straight to software. Shared via
    /// `Arc` so a clone cheaply references the same breaker.
    degraded: Arc<AtomicU8>,
    /// Device-set fingerprint captured when the breaker engaged, so a later
    /// device hot-plug / substitution can be detected (and the breaker
    /// re-armed) instead of staying stuck on software. Shared via `Arc`.
    degraded_device: Arc<std::sync::Mutex<String>>,
    /// Monotonic timestamp of the degrade — the auto-heal window starts here:
    /// after [`Self::hwaccel_recovery_grace`] the breaker re-probes and
    /// re-arms even with an unchanged device set, so a transient driver/GPU
    /// hiccup can't stick the pipeline on software forever.
    degraded_at: Arc<std::sync::Mutex<Option<std::time::Instant>>>,
    /// Grace period after a degrade before the breaker auto-re-probes.
    hwaccel_recovery_grace: Duration,
    /// Wall-clock budget for one hwaccel generation job. A job that completes
    /// at or beyond this is treated as pathologically slow and degrades the
    /// pipeline (the AMD/VAAPI case: 100-200 s hwaccel vs seconds software).
    hwaccel_time_budget: Duration,
}

impl FfmpegTrickplayRunner {
    /// Create a runner using the default `ffmpeg` binary from `PATH`.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        interval_seconds: u32,
        thumb_width: u32,
        thumb_height: u32,
        tile_columns: u32,
        jpeg_quality: u32,
        ffmpeg_threads: u32,
        filter_threads: u32,
        hwaccel: HwAccel,
        hwaccel_device: u32,
        pool_parallelism: usize,
    ) -> Self {
        Self {
            ffmpeg: FFMPEG.to_owned(),
            interval_seconds,
            thumb_width,
            thumb_height,
            tile_columns,
            jpeg_quality,
            ffmpeg_threads,
            filter_threads,
            hwaccel,
            hwaccel_device,
            pool_parallelism,
            overrides: None,
            degraded: Arc::new(AtomicU8::new(HW_GRADED)),
            degraded_device: Arc::new(std::sync::Mutex::new(String::new())),
            degraded_at: Arc::new(std::sync::Mutex::new(None)),
            hwaccel_recovery_grace: Duration::from_secs(DEFAULT_HWACCEL_RECOVERY_GRACE_SECS),
            hwaccel_time_budget: Duration::from_secs(DEFAULT_HWACCEL_TIME_BUDGET_SECS),
        }
    }

    /// Attach the hot-override source — enables the hot jpeg-quality and
    /// frame-geometry overrides. Called from the binary crate.
    pub fn with_overrides(
        mut self,
        overrides: std::sync::Arc<dyn TrickplayOverrideSource>,
    ) -> Self {
        self.overrides = Some(overrides);
        self
    }

    /// Set the hwaccel time budget for one generation job (from config). When
    /// a hwaccel job takes this long or longer, the runner degrades to
    /// software for the rest of the run. `0` disables the slowness guard.
    pub fn with_hwaccel_time_budget(mut self, secs: u64) -> Self {
        self.hwaccel_time_budget = if secs == 0 {
            // 0 = never degrade on slowness (still degrade on hard errors).
            Duration::from_secs(u64::MAX)
        } else {
            Duration::from_secs(secs)
        };
        self
    }

    /// Set the auto-heal grace period: how long the circuit-breaker stays
    /// degraded before it re-probes and re-arms. `0` disables auto-heal
    /// (device-change re-arming only, the original behavior).
    pub fn with_hwaccel_recovery_grace(mut self, grace: Duration) -> Self {
        self.hwaccel_recovery_grace = grace;
        self
    }

    /// True when the circuit-breaker has degraded this pipeline to software.
    pub fn is_degraded(&self) -> bool {
        self.degraded.load(Ordering::Relaxed) == HW_DEGRADED
    }

    /// Reset the circuit-breaker (e.g. on a config/device change). Returns the
    /// prior state.
    pub fn reset_degraded(&self) -> bool {
        self.degraded
            .compare_exchange(HW_DEGRADED, HW_GRADED, Ordering::Relaxed, Ordering::Relaxed)
            .is_ok()
    }

    /// Mark the pipeline degraded. Returns `true` (and logs a one-time warn)
    /// only for the **first** degrade — subsequent items proceed silently.
    /// Records the current device-set fingerprint (`fingerprint` — computed
    /// by the async caller via [`crate::hardware::device_fingerprint`] so no
    /// blocking `std::fs` runs on the async worker,) so a later
    /// device change can be detected ([`Self::can_attempt_hw`]) and the
    /// breaker re-armed instead of staying stuck on software.
    fn degrade(&self, cause: &str, fingerprint: &str) -> bool {
        let first = self
            .degraded
            .compare_exchange(HW_GRADED, HW_DEGRADED, Ordering::Relaxed, Ordering::Relaxed)
            .is_ok();
        if first {
            *self
                .degraded_device
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = fingerprint.to_owned();
            *self.degraded_at.lock().unwrap_or_else(|e| e.into_inner()) =
                Some(std::time::Instant::now());
            tracing::warn!(
                hwaccel = ?self.hwaccel,
                cause,
                recovery_grace_s = self.hwaccel_recovery_grace.as_secs(),
                "hardware acceleration unreliable for trickplay — disabling for this run; using software decode (auto re-probed on device change, after the recovery grace, or restart)"
            );
        }
        first
    }

    /// Whether this item may attempt hardware decode (Part 2.2 — re-probe on
    /// device change). When the breaker is open, compares the device-set
    /// fingerprint recorded at degrade time against the live one; if the set
    /// changed (GPU hot-plug / substitution / driver node reappearing), it
    /// re-arms the breaker and re-runs the boot probe, then attempts hwaccel
    /// for this item if the probe still passes. When the breaker is closed
    /// (never degraded) it just returns `true`.
    async fn can_attempt_hw(&self) -> bool {
        if !self.is_degraded() {
            return true;
        }
        // Degraded: re-check the device set cheaply (once per item while
        // degraded, not per frame). If unchanged, stay on software. The live
        // scan runs off the async executor.
        let live = crate::hardware::device_fingerprint().await;
        let recorded = self
            .degraded_device
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if !recorded.is_empty() && live == recorded {
            // Device set unchanged — auto-heal: a transient driver/GPU
            // hiccup must not stick the pipeline on software forever. Re-probe
            // once the recovery grace has elapsed (0 grace = disabled).
            let grace_elapsed = self
                .degraded_at
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .is_some_and(|t| t.elapsed() >= self.hwaccel_recovery_grace);
            if !grace_elapsed {
                return false;
            }
        }
        // Device set changed, or the recovery grace elapsed: re-arm and
        // re-probe once. If the probe passes, this item retries hwaccel. A
        // FAILED re-probe re-opens the breaker (restarting the grace window)
        // so a genuinely broken GPU isn't re-probed on every item — the
        // device-change path shares this guard.
        let was_degraded = self.reset_degraded();
        let probe_ok = self
            .hwaccel
            .validate(&self.ffmpeg, self.hwaccel_device)
            .await
            .is_ok();
        if !probe_ok && was_degraded {
            tracing::warn!(
                hwaccel = ?self.hwaccel,
                "hwaccel re-probe failed after recovery grace — staying on software until the next grace window"
            );
            self.degrade("hwaccel re-probe failed", &live);
        }
        probe_ok
    }

    /// The effective jpeg quality at this moment: the hot DB override when
    /// present, otherwise the construction-time value.
    pub fn effective_jpeg_quality(&self) -> u32 {
        if let Some(overrides) = &self.overrides
            && let Some(q) = overrides.get_u32("trickplay.jpeg_quality")
        {
            return q;
        }
        self.jpeg_quality
    }

    /// The effective frame interval at this moment — hot DB override wins.
    pub fn effective_interval_seconds(&self) -> u32 {
        self.effective_u32("trickplay.interval_seconds", self.interval_seconds)
    }

    /// The effective thumbnail width at this moment — hot DB override wins.
    pub fn effective_thumb_width(&self) -> u32 {
        self.effective_u32("trickplay.thumb_width", self.thumb_width)
    }

    /// The effective thumbnail height at this moment — hot DB override wins.
    pub fn effective_thumb_height(&self) -> u32 {
        self.effective_u32("trickplay.thumb_height", self.thumb_height)
    }

    /// The effective sprite tile-column count at this moment — hot override wins.
    pub fn effective_tile_columns(&self) -> u32 {
        self.effective_u32("trickplay.tile_columns", self.tile_columns)
    }

    /// The effective ffmpeg decode-thread count at this moment. When the
    /// config leaves it at 0 (auto), the host's cores are divided across the
    /// concurrent generation jobs instead of letting every ffmpeg process
    /// claim every core.
    pub fn effective_ffmpeg_threads(&self) -> u32 {
        let explicit = self.effective_u32("trickplay.ffmpeg_threads", self.ffmpeg_threads);
        if explicit > 0 {
            explicit
        } else {
            self.effective_auto_threads()
        }
    }

    /// The effective ffmpeg filter-thread count at this moment. Same auto
    /// resolution as [`effective_ffmpeg_threads`](Self::effective_ffmpeg_threads)
    /// — the fps/scale/tile chain is tiny, so auto never exceeds the per-job
    /// decode budget.
    pub fn effective_filter_threads(&self) -> u32 {
        let explicit = self.effective_u32("trickplay.filter_threads", self.filter_threads);
        if explicit > 0 {
            explicit
        } else {
            self.effective_auto_threads()
        }
    }

    /// Auto thread budget for one generation job: host cores divided across
    /// the jobs that may run concurrently, floored at 1 and capped at 4.
    /// Keeping the total (`jobs × per-job`) at or below the core count is
    /// what stops a wide software-decode pool from thrashing the host.
    fn effective_auto_threads(&self) -> u32 {
        let cores = std::thread::available_parallelism()
            .map(|n| n.get() as u32)
            .unwrap_or(1);
        auto_threads_for(cores, self.pool_parallelism)
    }

    /// Read one hot u32 override from the config store, falling back to the
    /// construction-time value when the store is absent or the key unknown.
    fn effective_u32(&self, key: &str, fallback: u32) -> u32 {
        if let Some(overrides) = &self.overrides
            && let Some(v) = overrides.get_u32(key)
        {
            return v;
        }
        fallback
    }

    /// Create a runner using a specific executable (for tests with stubs).
    #[allow(clippy::too_many_arguments)]
    pub fn with_executable(
        ffmpeg: impl Into<String>,
        interval_seconds: u32,
        thumb_width: u32,
        thumb_height: u32,
        tile_columns: u32,
        jpeg_quality: u32,
        ffmpeg_threads: u32,
        filter_threads: u32,
        hwaccel: HwAccel,
        hwaccel_device: u32,
    ) -> Self {
        Self {
            ffmpeg: ffmpeg.into(),
            interval_seconds,
            thumb_width,
            thumb_height,
            tile_columns,
            jpeg_quality,
            ffmpeg_threads,
            filter_threads,
            hwaccel,
            hwaccel_device,
            // Test constructor: no call sites size a pool, so auto threading
            // assumes a single job (full core budget, capped at 4).
            pool_parallelism: 1,
            overrides: None,
            degraded: Arc::new(AtomicU8::new(HW_GRADED)),
            degraded_device: Arc::new(std::sync::Mutex::new(String::new())),
            degraded_at: Arc::new(std::sync::Mutex::new(None)),
            hwaccel_recovery_grace: Duration::from_secs(DEFAULT_HWACCEL_RECOVERY_GRACE_SECS),
            hwaccel_time_budget: Duration::from_secs(DEFAULT_HWACCEL_TIME_BUDGET_SECS),
        }
    }
}

#[async_trait]
impl TrickplayRunner for FfmpegTrickplayRunner {
    async fn generate_sprite(
        &self,
        input: &Path,
        output_path: &Path,
        tile_rows: u32,
    ) -> Result<bool, TrickplayError> {
        self.generate_sprite_impl(input, output_path, tile_rows, None, true)
            .await
    }

    async fn generate_sprite_with_codec(
        &self,
        input: &Path,
        output_path: &Path,
        tile_rows: u32,
        video_codec: Option<&str>,
    ) -> Result<bool, TrickplayError> {
        let stream_map = match video_codec {
            // Resolve the video stream whose codec matches the probe — a
            // still-image cover track (embedded MJPEG sprite) would otherwise
            // win ffmpeg's default "best video" selection by resolution and
            // yield an empty sprite (see `resolve_video_stream`).
            Some(codec) => self.resolve_video_stream(input, codec).await,
            None => None,
        };
        let is_av1 = video_codec.is_some_and(|c| c.eq_ignore_ascii_case("av1"));
        // Adaptive keyframe-skip fast path: `-skip_frame nokey` (keyframe-only
        // decode, the 20-30x win) works on well-formed AV1, but some real-world
        // AV1 files are keyframe-less — av1an chunk-concat remuxes (test-drive
        // 7, Doctor Strange: every frame is INTER) make dav1d decode ZERO
        // frames, ffmpeg exits 0 with no sprite. Retry those once with a full
        // decode. Non-AV1 codecs keep the single fast attempt — they cannot be
        // keyframe-less.
        let attempt = |skip_keyframes| {
            self.generate_sprite_impl(input, output_path, tile_rows, stream_map, skip_keyframes)
        };
        match attempt(true).await {
            Err(TrickplayError::GenerationFailed {
                empty_output: true, ..
            }) if is_av1 => {
                tracing::warn!(
                    path = %input.display(),
                    "AV1 keyframe-skip decoded no frames — retrying with a full decode (keyframe-less stream?)"
                );
                attempt(false).await
            }
            other => other,
        }
    }

    fn uses_hwaccel(&self) -> bool {
        self.hwaccel.is_active()
    }
}

impl FfmpegTrickplayRunner {
    /// The circuit-breaker + hwaccel/software fallback body shared by
    /// [`generate_sprite`](TrickplayRunner::generate_sprite) and
    /// [`generate_sprite_with_codec`](TrickplayRunner::generate_sprite_with_codec).
    async fn generate_sprite_impl(
        &self,
        input: &Path,
        output_path: &Path,
        tile_rows: u32,
        stream_map: Option<usize>,
        skip_keyframes: bool,
    ) -> Result<bool, TrickplayError> {
        // Circuit-breaker (Part 2): once degraded we skip the hwaccel attempt
        // and go straight to software, UNLESS the device set changed — then we
        // re-arm and re-probe once so a hot-plugged/replaced GPU isn't ignored
        // for the rest of the run. The first degrade emits a one-time warn;
        // subsequent items use software silently.
        let try_hw = self.hwaccel.is_active() && self.can_attempt_hw().await;
        if try_hw {
            let start = Instant::now();
            match generate_sprite_with_ffmpeg(
                self,
                input,
                output_path,
                tile_rows,
                stream_map,
                skip_keyframes,
            )
            .await
            {
                Ok(()) => {
                    // Pathological slowness guard: a hwaccel job that *succeeds*
                    // but exceeds the budget is still a reason to fail closed —
                    // the AMD/VAAPI case is unusably slow, not hard-failing.
                    if start.elapsed() >= self.hwaccel_time_budget {
                        self.degrade(
                            "hwaccel generation exceeded the time budget",
                            &crate::hardware::device_fingerprint().await,
                        );
                    }
                    // The decode read the whole file in one pass — don't leave
                    // its pages pinned in the cgroup's file cache (cgroup memory
                    // accounting counts them; a full-library pass would otherwise
                    // show as multi-GB "memory" long after the work finished).
                    crate::util::drop_file_page_cache(input);
                    return Ok(true);
                }
                Err(e) => {
                    self.degrade(
                        "hwaccel generation failed",
                        &crate::hardware::device_fingerprint().await,
                    );
                    tracing::debug!(
                        path = %input.display(),
                        hwaccel = ?self.hwaccel,
                        error = %e,
                        "hwaccel sprite generation failed — falling back to software for this item"
                    );
                    // Fall through to the software-only retry for this item.
                }
            }
        }
        // Software path (or a degraded/failed hwaccel fallback): create a
        // software-only copy and run. `overrides` / `degraded` fields stay
        // shared via the clone (Arc), so the breaker state is consistent.
        let sw_runner = Self {
            hwaccel: HwAccel::None,
            ..self.clone()
        };
        let result = generate_sprite_with_ffmpeg(
            &sw_runner,
            input,
            output_path,
            tile_rows,
            stream_map,
            skip_keyframes,
        )
        .await;
        // Same one-pass full-file decode — drop the source's pages even when
        // the software retry failed (it may have read most of the file before
        // erroring). Best-effort: never masks the generation error.
        crate::util::drop_file_page_cache(input);
        result?;
        Ok(false)
    }

    /// Resolve the index of the video stream whose codec matches `codec`,
    /// via a header-only ffprobe pass. Returns `None` when the probe fails
    /// or no stream matches — the caller then falls back to ffmpeg's default
    /// stream selection (status quo).
    async fn resolve_video_stream(&self, input: &Path, codec: &str) -> Option<usize> {
        // The ffprobe binary next to this runner's ffmpeg (the mariner image
        // ships both on PATH; a test stub path yields a missing ffprobe →
        // `None` → no map, status quo).
        let ffprobe = self.ffmpeg.replacen("ffmpeg", "ffprobe", 1);
        let mut cmd = tokio::process::Command::new(&ffprobe);
        cmd.arg("-hide_banner")
            .arg("-v")
            .arg("error")
            .arg("-select_streams")
            .arg("v")
            .arg("-show_entries")
            .arg("stream=index,codec_name")
            .arg("-of")
            .arg("csv=p=0")
            .arg(input);
        let output = match tokio::time::timeout(Duration::from_secs(15), cmd.output()).await {
            Ok(Ok(out)) if out.status.success() => out,
            _ => return None,
        };
        let stdout = String::from_utf8_lossy(&output.stdout);
        stdout.lines().find_map(|line| {
            let mut it = line.split(',');
            let idx = it.next()?.trim().parse::<usize>().ok()?;
            let codec_name = it.next()?.trim();
            codec_name.eq_ignore_ascii_case(codec).then_some(idx)
        })
    }
}

// ---------------------------------------------------------------------------
// Sprite generation
// ---------------------------------------------------------------------------

/// Run ffmpeg to produce a tiled sprite sheet.
///
/// Config (interval, thumb size, columns, quality, threads) lives on
/// [`FfmpegTrickplayRunner`]. Only per-item params are passed here:
/// `input`, `output_path`, and `tile_rows` (which depends on the
/// item's duration).
///
/// ```text
/// ffmpeg -hide_banner -loglevel error \
///   -i "$INPUT" \
///   -vf "fps=1/$INTERVAL,scale=${W}:${H},tile=${COLS}x${ROWS},format=yuvj420p" \
///   -q:v $QUALITY -an -fps_mode vfr \
///   "$OUTPUT"
/// ```
///
/// `format=yuvj420p` forces a full-range JPEG pixel format: JPEG is full-range,
/// and a limited-range source (e.g. AV1 decodes to `yuv420p`/`tv` range) trips
/// the static ffmpeg artifact's mjpeg encoder with "Non full-range YUV is
/// non-standard" / `strict_std_compliance`, leaving a zero-frame sprite.
async fn generate_sprite_with_ffmpeg(
    runner: &FfmpegTrickplayRunner,
    input: &Path,
    output_path: &Path,
    tile_rows: u32,
    stream_map: Option<usize>,
    skip_keyframes: bool,
) -> Result<(), TrickplayError> {
    // Build the filter graph: fps + scale + tile. Geometry is hot — read the
    // effective values so a settings change applies to the next generation job
    // (the service computes frame-count/manifest from the same values).
    let interval = runner.effective_interval_seconds();
    let width = runner.effective_thumb_width();
    let height = runner.effective_thumb_height();
    let columns = runner.effective_tile_columns();
    let vf = format!(
        "fps=1/{},scale={}:{},tile={}x{},format=yuvj420p",
        interval, width, height, columns, tile_rows
    );

    let mut cmd = tokio::process::Command::new(&runner.ffmpeg);
    cmd.arg("-hide_banner").arg("-loglevel").arg("error");

    // Decode only keyframes — the 20-30x speed win. `fps=1/N` in the filter
    // graph discards most decoded frames, but ffmpeg still decodes and scales
    // EVERY input frame to find them; for a 2h film that's ~200k frames just
    // to keep ~600. Skipping non-keyframes cuts the decode set by 20-30x.
    // (Note: `-skip_frame nokey` needs software decode — hardware hwaccel
    // below degrades to this faster keyframe path.)
    //
    // AV1 is adaptive at the caller (`generate_sprite_with_codec`): the fast
    // path is attempted first, but a keyframe-less AV1 stream (av1an
    // chunk-concat remuxes — test-drive 7: Doctor Strange is all-INTER) makes
    // dav1d decode ZERO frames, ffmpeg exits 0 with no sprite, and the item
    // is retried once with a full decode.
    if skip_keyframes {
        cmd.arg("-skip_frame").arg("nokey");
    }

    // Inject hwaccel flags before `-i` when hardware decode is active.
    if runner.hwaccel.is_active() {
        cmd.arg("-hwaccel").arg(runner.hwaccel.ffmpeg_flag());
        for flag in &runner.hwaccel.extra_flags(runner.hwaccel_device) {
            cmd.arg(flag);
        }
    }

    cmd.arg("-i").arg(input.as_os_str());

    // Explicit stream selection (Issue 22): map the video stream the caller
    // resolved (the one matching the probe's codec) instead of letting ffmpeg
    // pick "best" by resolution — a still-image cover track (an embedded
    // MJPEG sprite sheet at 0.0001 fps, first in the file) would win by
    // resolution and decode to zero frames, an empty sprite, and a phantom
    // DB row. The index is the stream's ABSOLUTE file index (ffprobe
    // `stream=index`), so the map is `0:{idx}` — NOT the per-type `0:v:{idx}`
    // ("the N-th video stream"), which matches nothing when the video is not
    // among the first N streams and fails the whole run (`Stream map ''
    // matches no streams` — the same absolute-vs-ordinal rule the subtitle
    // extractor and the markers service document). `None` keeps the
    // status-quo default selection.
    if let Some(idx) = stream_map {
        cmd.arg("-map").arg(format!("0:{idx}"));
    }

    cmd.arg("-vf")
        .arg(&vf)
        .arg("-q:v")
        .arg(runner.effective_jpeg_quality().to_string())
        .arg("-an")
        .arg("-fps_mode")
        .arg("vfr");

    if runner.effective_ffmpeg_threads() > 0 {
        cmd.arg("-threads")
            .arg(runner.effective_ffmpeg_threads().to_string());
    }
    if runner.effective_filter_threads() > 0 {
        cmd.arg("-filter_threads")
            .arg(runner.effective_filter_threads().to_string());
    }

    cmd.arg(output_path.as_os_str());

    let output = cmd.output().await.map_err(|e| {
        TrickplayError::SpawnError(format!("failed to spawn {}: {e}", runner.ffmpeg))
    })?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(TrickplayError::GenerationFailed {
            path: input.display().to_string(),
            stderr: stderr.trim().to_string(),
            empty_output: false,
        });
    }

    // Guard (Issue 22): an exit-0 with no output file means the selected
    // video stream yielded zero frames (a still/cover track, or a decoder
    // that produced nothing) — fail loudly instead of storing a phantom row
    // that 404s forever and re-triggers the self-heal. The hwaccel arm's
    // failure here falls through to the software retry, which re-checks.
    // Existence (not size) is the test: ffmpeg's image2 muxer never creates
    // the file unless a frame arrives, so a present file means frames flowed.
    if tokio::fs::metadata(output_path).await.is_err() {
        return Err(TrickplayError::GenerationFailed {
            path: input.display().to_string(),
            stderr: "ffmpeg exited 0 but produced no sprite file — the selected video stream yielded no frames (embedded still/cover track?)"
                .to_owned(),
            empty_output: true,
        });
    }

    Ok(())
}

// ---------------------------------------------------------------------------
// Manifest computation (pure, no I/O)
// ---------------------------------------------------------------------------

/// A single frame entry in the trickplay manifest.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct TrickplayFrame {
    /// Timestamp in seconds for this thumbnail.
    #[serde(rename = "t")]
    pub timestamp: f64,
    /// X pixel offset of this frame in the sprite sheet.
    #[serde(rename = "x")]
    pub x: u32,
    /// Y pixel offset of this frame in the sprite sheet.
    #[serde(rename = "y")]
    pub y: u32,
}

/// Build the manifest JSON from generation parameters.
///
/// Pure computation — no I/O. The manifest is a JSON array of
/// `[{ "t": seconds, "x": px, "y": px },...]` mapping each frame index
/// to its timestamp and grid position.
///
/// Parameters:
/// - `frame_count` — total number of frames (from `ceil(duration / interval)`)
/// - `interval_seconds` — seconds between frames
/// - `thumb_width`, `thumb_height` — per-thumbnail pixel dimensions
/// - `tile_columns` — number of columns in the grid
pub fn build_manifest(
    frame_count: u32,
    interval_seconds: u32,
    thumb_width: u32,
    thumb_height: u32,
    tile_columns: u32,
) -> Vec<TrickplayFrame> {
    (0..frame_count)
        .map(|i| {
            let col = i % tile_columns;
            let row = i / tile_columns;
            TrickplayFrame {
                timestamp: (i as f64) * (interval_seconds as f64),
                x: col * thumb_width,
                y: row * thumb_height,
            }
        })
        .collect()
}

/// Serialize the manifest to a JSON string.
pub fn manifest_to_json(frames: &[TrickplayFrame]) -> Result<String, TrickplayError> {
    serde_json::to_string(frames).map_err(|e| TrickplayError::ManifestError(e.to_string()))
}

// ---------------------------------------------------------------------------
// Error type
// ---------------------------------------------------------------------------

/// Errors that can occur during trickplay sprite generation.
#[derive(Error, Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum TrickplayError {
    /// Failed to spawn the ffmpeg process.
    #[error("failed to spawn ffmpeg: {0}")]
    SpawnError(String),

    /// ffmpeg ran but failed to produce a sprite.
    #[error("ffmpeg generation failed for {path}: {stderr}")]
    GenerationFailed {
        path: String,
        stderr: String,
        /// Exit 0 but no sprite file was written (the selected stream decoded
        /// zero frames). Distinct from a nonzero ffmpeg exit so callers can
        /// retry the item differently — the AV1 keyframe-less fallback.
        empty_output: bool,
    },

    /// Failed to serialize the manifest JSON.
    #[error("manifest serialization error: {0}")]
    ManifestError(String),
}

// ---------------------------------------------------------------------------
// Utility: compute tile rows
// ---------------------------------------------------------------------------

/// Compute the number of tile rows needed for a given frame count and column
/// count, rounding up so a partial last row is still a whole row.
///
/// ```text
/// tile_rows(72, 10) == 8   // 7 full rows + 2 spillover
/// tile_rows(100, 10) == 10 // exactly full
/// tile_rows(1, 10) == 1
/// ```
pub fn tile_rows(frame_count: u32, tile_columns: u32) -> u32 {
    frame_count.div_ceil(tile_columns)
}

/// Per-job thread budget when threading is left at auto (0): host `cores`
/// divided across the `jobs` that may run concurrently, floored at 1 and
/// capped at 4. The cap keeps a single wide job from monopolizing the host
/// and bounds memory (each decode thread carries frame buffers); users who
/// want a higher per-job ceiling set `trickplay.ffmpeg_threads` explicitly.
pub fn auto_threads_for(cores: u32, jobs: usize) -> u32 {
    (cores / jobs.max(1) as u32).clamp(1, 4)
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    // ── tile_rows ────────────────────────────────────────────────────────

    #[test]
    fn tile_rows_exact_fit() {
        assert_eq!(tile_rows(100, 10), 10);
    }

    #[test]
    fn tile_rows_partial_last_row() {
        assert_eq!(tile_rows(72, 10), 8);
        assert_eq!(tile_rows(71, 10), 8);
    }

    #[test]
    fn tile_rows_single_frame() {
        assert_eq!(tile_rows(1, 10), 1);
    }

    #[test]
    fn tile_rows_zero_frames() {
        assert_eq!(tile_rows(0, 10), 0);
    }

    // ── auto_threads_for ───────────────────────────────────────────────────

    #[test]
    fn auto_threads_divides_cores_across_jobs() {
        // 16 cores / 10 concurrent jobs = 1 thread per job — the reported
        // outage config. Total (10 × 1) stays under the core count.
        assert_eq!(auto_threads_for(16, 10), 1);
        assert_eq!(auto_threads_for(16, 2), 4);
        assert_eq!(auto_threads_for(16, 4), 4);
        assert_eq!(auto_threads_for(8, 2), 4);
    }

    #[test]
    fn auto_threads_never_zero_and_caps_per_job() {
        // More jobs than cores never floors below 1.
        assert_eq!(auto_threads_for(4, 16), 1);
        // A single job gets the capped budget, not every core.
        assert_eq!(auto_threads_for(64, 1), 4);
        // Zero jobs (defensive) behaves like one job.
        assert_eq!(auto_threads_for(8, 0), 4);
    }

    // ── build_manifest ───────────────────────────────────────────────────

    #[test]
    fn manifest_one_frame() {
        let frames = build_manifest(1, 10, 320, 180, 10);
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].timestamp, 0.0);
        assert_eq!(frames[0].x, 0);
        assert_eq!(frames[0].y, 0);
    }

    #[test]
    fn manifest_first_row() {
        let frames = build_manifest(10, 10, 320, 180, 10);
        assert_eq!(frames.len(), 10);
        for (i, frame) in frames.iter().enumerate() {
            assert_eq!(frame.timestamp, (i as f64) * 10.0);
            assert_eq!(frame.x, (i as u32) * 320);
            assert_eq!(frame.y, 0);
        }
    }

    #[test]
    fn manifest_second_row() {
        let frames = build_manifest(12, 5, 160, 90, 5);
        // Frame 0-4: first row.
        for (i, frame) in frames.iter().enumerate().take(5) {
            assert_eq!(frame.x, (i as u32) * 160);
            assert_eq!(frame.y, 0);
        }
        // Frame 5-9: second row.
        for (i, frame) in frames.iter().enumerate().skip(5).take(5) {
            assert_eq!(frame.x, ((i - 5) as u32) * 160);
            assert_eq!(frame.y, 90);
        }
        // Frame 10-11: third row.
        assert_eq!(frames[10].x, 0);
        assert_eq!(frames[10].y, 180);
        assert_eq!(frames[11].x, 160);
        assert_eq!(frames[11].y, 180);
    }

    #[test]
    fn manifest_json_roundtrip() {
        let frames = build_manifest(3, 10, 320, 180, 10);
        let json = manifest_to_json(&frames).expect("serialize");
        let parsed: Vec<TrickplayFrame> = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(parsed.len(), 3);
        assert_eq!(parsed[0].timestamp, 0.0);
        assert_eq!(parsed[1].timestamp, 10.0);
        assert_eq!(parsed[2].timestamp, 20.0);
    }

    // ── Part 1: representative decode probe ────────────────────────────────

    /// A unique per-call temp dir. Uses an atomic counter (not the thread
    /// name, which the test harness may leave unset) so two tests can never
    /// share a stub path — a shared path races `write` against a concurrent
    /// `exec`, which the kernel rejects with `ETXTBSY`.
    fn test_tmp(tag: &str) -> PathBuf {
        static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "mariner_trickplay_test_{}_{}_{n}",
            tag,
            std::process::id(),
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Write an executable stub ffmpeg. Every invocation appends to `log`; on
    /// a `-hwaccel` invocation it behaves per `hwaccel_behavior`
    /// ("fail" = decode error, "ok" = succeeds, "slow" = succeeds after 2 s),
    /// otherwise (encode / software generation) it touches the last arg
    /// (the output path) and exits 0.
    fn write_stub_ffmpeg(dir: &Path, log: &Path, hwaccel_behavior: &str) -> String {
        let script = format!(
            r#"#!/bin/sh
out=""
for a in "$@"; do out="$a"; done
case "$*" in
  *-hwaccel*)
    echo "hwaccel" >> "{log}"
    case "{hwaccel_behavior}" in
      fail) echo "os_same_file_description" >&2; exit 1;;
      slow) sleep 2; touch "$out"; exit 0;;
      ok)   echo "Decode to surface" >&2; touch "$out"; exit 0;;
    esac
    ;;
  *)
    echo "other" >> "{log}"
    touch "$out"
    exit 0
    ;;
esac
"#,
            log = log.display(),
            hwaccel_behavior = hwaccel_behavior
        );
        let path = dir.join("ffmpeg-stub.sh");
        let tmp = dir.join(format!("ffmpeg-stub.{}.tmp", std::process::id()));
        std::fs::write(&tmp, script).unwrap();
        let mut permissions = std::fs::metadata(&tmp).unwrap().permissions();
        std::os::unix::fs::PermissionsExt::set_mode(&mut permissions, 0o755);
        std::fs::set_permissions(&tmp, permissions).unwrap();
        std::fs::rename(&tmp, &path).unwrap();
        path.to_string_lossy().into_owned()
    }

    fn read_log(log: &Path) -> Vec<String> {
        std::fs::read_to_string(log)
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    /// Write a stub ffmpeg that logs the FULL argument line of every
    /// invocation and always succeeds — used to assert the probe arg shape
    /// (`-hwaccel_output_format vaapi` on the codec probe, absent on the
    /// boot validate).
    fn write_args_logging_stub(dir: &Path, log: &Path) -> String {
        let script = format!(
            r#"#!/bin/sh
out=""
for a in "$@"; do out="$a"; done
case "$*" in
  *-hwaccel*)
    echo "hwaccel $*" >> "{log}"
    echo "Decode to surface" >&2; touch "$out"; exit 0;;
  *)
    echo "other $*" >> "{log}"
    touch "$out"; exit 0;;
esac
"#,
            log = log.display()
        );
        let path = dir.join("ffmpeg-stub.sh");
        let tmp = dir.join(format!("ffmpeg-stub.{}.tmp", std::process::id()));
        std::fs::write(&tmp, script).unwrap();
        let mut permissions = std::fs::metadata(&tmp).unwrap().permissions();
        std::os::unix::fs::PermissionsExt::set_mode(&mut permissions, 0o755);
        std::fs::set_permissions(&tmp, permissions).unwrap();
        std::fs::rename(&tmp, &path).unwrap();
        path.to_string_lossy().into_owned()
    }

    #[tokio::test]
    async fn decode_probe_encodes_then_decodes_with_hwaccel_flags() {
        let _guard = crate::SUBPROCESS_TEST_LOCK.lock().await;
        // Encode succeeds, hwaccel decode succeeds → validate is OK.
        let dir = test_tmp("probe_ok");
        let log = dir.join("log");
        let stub = write_stub_ffmpeg(&dir, &log, "ok");
        let result = HwAccel::Vaapi.validate(&stub, 0).await;
        assert!(
            result.is_ok(),
            "healthy hwaccel should validate: {result:?}"
        );
        // The probe must exercise both the encode (source prep) and decode
        // (hwaccel) steps.
        let calls = read_log(&log);
        assert!(
            calls.iter().any(|c| c == "other"),
            "encode step ran: {calls:?}"
        );
        assert!(
            calls.iter().any(|c| c == "hwaccel"),
            "decode step ran: {calls:?}"
        );
    }

    #[tokio::test]
    async fn decode_probe_fails_closed_when_hwaccel_decode_fails() {
        let _guard = crate::SUBPROCESS_TEST_LOCK.lock().await;
        // The amdgpu `os_same_file_description` case: encode succeeds but the
        // hwaccel decode fails → the probe must fail (so the pipeline fails
        // closed to software before any item work).
        let dir = test_tmp("probe_fail");
        let log = dir.join("log");
        let stub = write_stub_ffmpeg(&dir, &log, "fail");
        let result = HwAccel::Vaapi.validate(&stub, 0).await;
        let err = result.expect_err("decode failure must fail the probe");
        assert!(
            err.contains("not available") && err.contains("os_same_file_description"),
            "error surfaces the driver failure: {err}"
        );
    }

    #[tokio::test]
    async fn decode_probe_skips_when_software() {
        let _guard = crate::SUBPROCESS_TEST_LOCK.lock().await;
        let dir = test_tmp("probe_none");
        let stub = write_stub_ffmpeg(&dir, &dir.join("log"), "ok");
        // No hwaccel → nothing to probe.
        assert!(HwAccel::None.validate(&stub, 0).await.is_ok());
    }

    #[tokio::test]
    async fn validate_codec_probes_surface_decode_shape_for_vaapi() {
        let _guard = crate::SUBPROCESS_TEST_LOCK.lock().await;
        // The HLS GPU-ladder gate must probe the device-surface shape
        // (`-hwaccel_output_format vaapi`): the auto-download form
        // false-positived for AV1 on VCN-2 (the boot probe claimed
        // `av1_hw_decode=true` while the real trickplay run then failed with
        // "hwaccel generation failed"). The boot `validate` (trickplay gate)
        // keeps the auto-download shape — its runtime filter chain consumes
        // CPU-side frames.
        let dir = test_tmp("probe_surface");
        let log = dir.join("log");
        let stub = write_args_logging_stub(&dir, &log);

        assert!(HwAccel::Vaapi.validate_codec(&stub, 0, "av1").await.is_ok());
        let calls = read_log(&log);
        let decode_call = calls
            .iter()
            .find(|c| c.contains("-hwaccel"))
            .expect("decode probe ran");
        assert!(
            decode_call.contains("-hwaccel_output_format vaapi"),
            "validate_codec must probe the surface shape: {decode_call}"
        );

        let dir2 = test_tmp("probe_autodl");
        let log2 = dir2.join("log");
        let stub2 = write_args_logging_stub(&dir2, &log2);
        assert!(HwAccel::Vaapi.validate(&stub2, 0).await.is_ok());
        let boot_calls = read_log(&log2);
        let boot_decode = boot_calls
            .iter()
            .find(|c| c.contains("-hwaccel"))
            .expect("boot decode probe ran");
        assert!(
            !boot_decode.contains("-hwaccel_output_format"),
            "boot validate must keep the auto-download shape: {boot_decode}"
        );
    }

    #[tokio::test]
    async fn generate_sprite_with_codec_maps_the_probed_video_stream_by_absolute_index() {
        let _guard = crate::SUBPROCESS_TEST_LOCK.lock().await;
        // Cover-track file (a still MJPEG first, the real av1 later): ffmpeg's
        // default "best video" selection (highest resolution) picks the cover
        // and the sprite comes out EMPTY. The codec-aware runner must map the
        // stream the probe identified — by its ABSOLUTE file index (`0:5`), not
        // the per-type ordinal `0:v:5` ("the 6th video stream"), which matches
        // nothing here and fails the run with `Stream map '' matches no
        // streams` (the recurring `0:v:5` generation failure).
        let dir = test_tmp("cover_track");
        let log = dir.join("log");
        let script = format!(
            r#"#!/bin/sh
case "$0" in
  *ffprobe*)
    echo "0,mjpeg"
    echo "5,av1"
    exit 0;;
esac
out=""
for a in "$@"; do out="$a"; done
case "$*" in
  *-hwaccel*)
    echo "hwaccel $*" >> "{log}"
    echo "Decode to surface" >&2; touch "$out"; exit 0;;
  *)
    echo "other $*" >> "{log}"
    touch "$out"; exit 0;;
esac
"#,
            log = log.display()
        );
        // The runner derives its ffprobe from the ffmpeg path ("ffmpeg" →
        // "ffprobe"), so the stub must exist under both names.
        for name in ["ffmpeg-stub.sh", "ffprobe-stub.sh"] {
            let path = dir.join(name);
            std::fs::write(&path, &script).unwrap();
            let mut permissions = std::fs::metadata(&path).unwrap().permissions();
            std::os::unix::fs::PermissionsExt::set_mode(&mut permissions, 0o755);
            std::fs::set_permissions(&path, permissions).unwrap();
        }
        let runner = FfmpegTrickplayRunner::with_executable(
            dir.join("ffmpeg-stub.sh").to_string_lossy().into_owned(),
            10,
            320,
            180,
            10,
            3,
            0,
            0,
            HwAccel::None,
            0,
        );
        let input = dir.join("in.mkv");
        std::fs::write(&input, b"fake").unwrap();
        let output = dir.join("sprite.jpg");

        let ok = runner
            .generate_sprite_with_codec(&input, &output, 76, Some("av1"))
            .await
            .unwrap();
        assert!(!ok, "software path reports no hwaccel");
        let calls = read_log(&log);
        let sprite_call = calls
            .iter()
            .find(|c| c.contains("-vf"))
            .expect("sprite generation ran");
        assert!(
            sprite_call.contains("-map 0:5") && !sprite_call.contains("-map 0:v:"),
            "sprite generation must map the probed stream by absolute index: {sprite_call}"
        );
    }

    #[tokio::test]
    async fn av1_sprite_generation_tries_keyframe_fast_path_first() {
        let _guard = crate::SUBPROCESS_TEST_LOCK.lock().await;
        // Test-drive 7: `-skip_frame nokey` works on well-formed AV1, so the
        // AV1 path must ATTEMPT the keyframe-only fast path first (instead of
        // always decoding fully).
        let dir = test_tmp("skip_frame_av1_fast");
        let log = dir.join("log");
        let stub = write_args_logging_stub(&dir, &log);
        let runner = FfmpegTrickplayRunner::with_executable(
            stub,
            10,
            320,
            180,
            10,
            3,
            0,
            0,
            HwAccel::None,
            0,
        );
        let input = dir.join("in.mkv");
        std::fs::write(&input, b"fake").unwrap();
        let output = dir.join("sprite.jpg");

        assert!(
            runner
                .generate_sprite_with_codec(&input, &output, 76, Some("av1"))
                .await
                .is_ok()
        );
        let calls = read_log(&log);
        let vf_calls: Vec<_> = calls.iter().filter(|c| c.contains("-vf")).collect();
        assert_eq!(
            vf_calls.len(),
            1,
            "well-formed AV1 succeeds on the fast path: {calls:?}"
        );
        assert!(
            vf_calls[0].contains("-skip_frame nokey"),
            "AV1 must attempt the keyframe-only fast path: {}",
            vf_calls[0]
        );
    }

    #[tokio::test]
    async fn av1_sprite_generation_retries_full_decode_when_keyframe_skip_is_empty() {
        let _guard = crate::SUBPROCESS_TEST_LOCK.lock().await;
        // Test-drive 7 (NAS-verified): some real-world AV1 files are
        // keyframe-less (av1an chunk-concat remuxes — Doctor Strange is
        // all-INTER), so `-skip_frame nokey` decodes ZERO frames and ffmpeg
        // exits 0 with no sprite. The AV1 path must retry the item once with a
        // full decode. Non-AV1 codecs keep the single keyframe-only attempt.
        let dir = test_tmp("skip_frame_av1_retry");
        let log = dir.join("log");
        let script = format!(
            r#"#!/bin/sh
case "$0" in
  *ffprobe*)
    exit 1;;  # probe unavailable → no stream map (status-quo selection)
esac
out=""
for a in "$@"; do out="$a"; done
case "$*" in
  *-skip_frame*)
    echo "skip $*" >> "{log}"
    exit 0;;  # keyframe-less AV1: "successful" run that writes no sprite
  *)
    echo "full $*" >> "{log}"
    touch "$out"; exit 0;;
esac
"#,
            log = log.display()
        );
        for name in ["ffmpeg-stub.sh", "ffprobe-stub.sh"] {
            let path = dir.join(name);
            std::fs::write(&path, &script).unwrap();
            let mut permissions = std::fs::metadata(&path).unwrap().permissions();
            std::os::unix::fs::PermissionsExt::set_mode(&mut permissions, 0o755);
            std::fs::set_permissions(&path, permissions).unwrap();
        }
        let runner = FfmpegTrickplayRunner::with_executable(
            dir.join("ffmpeg-stub.sh").to_string_lossy().into_owned(),
            10,
            320,
            180,
            10,
            3,
            0,
            0,
            HwAccel::None,
            0,
        );
        let input = dir.join("in.mkv");
        std::fs::write(&input, b"fake").unwrap();
        let output = dir.join("sprite.jpg");

        // AV1: fast attempt decodes nothing → the full-decode retry succeeds.
        assert!(
            runner
                .generate_sprite_with_codec(&input, &output, 76, Some("av1"))
                .await
                .is_ok()
        );
        assert!(
            output.exists(),
            "the full-decode retry must write the sprite"
        );
        let calls = read_log(&log);
        let vf_calls: Vec<_> = calls.iter().filter(|c| c.contains("-vf")).collect();
        assert_eq!(
            vf_calls.len(),
            2,
            "fast attempt + full-decode retry: {calls:?}"
        );
        assert!(
            vf_calls[0].contains("-skip_frame nokey"),
            "first attempt is the keyframe fast path: {}",
            vf_calls[0]
        );
        assert!(
            !vf_calls[1].contains("-skip_frame"),
            "retry drops keyframe skipping: {}",
            vf_calls[1]
        );

        // Non-AV1: the empty fast path is NOT retried (can't be keyframe-less).
        std::fs::remove_file(&output).unwrap();
        let err = runner
            .generate_sprite_with_codec(&input, &output, 76, Some("hevc"))
            .await
            .expect_err("non-AV1 must not retry the empty fast path");
        assert!(
            err.to_string().contains("no sprite file"),
            "error names the empty output: {err}"
        );
        let calls = read_log(&log);
        let hevc_gen: Vec<_> = calls.iter().filter(|c| c.contains("-vf")).collect();
        assert_eq!(
            hevc_gen.len(),
            vf_calls.len() + 1,
            "non-AV1 stays single-attempt: {calls:?}"
        );
    }

    #[tokio::test]
    async fn empty_sprite_output_fails_instead_of_storing_a_phantom_row() {
        let _guard = crate::SUBPROCESS_TEST_LOCK.lock().await;
        // A successful exit that produces NO output file (the zero-frame case
        // — e.g. a still cover track, or a keyframe-less stream on the
        // keyframe path) must fail the generation — the post-exit guard turns
        // the silent empty sprite into a logged failure instead of a DB row
        // whose sprite.jpg 404s forever and re-triggers the self-heal (Issue
        // 22). HEVC here: the AV1 empty-output retry is covered by
        // `av1_sprite_generation_retries_full_decode_when_keyframe_skip_is_empty`,
        // so this asserts the guard itself on a single attempt.
        let dir = test_tmp("empty_sprite");
        let script = r#"#!/bin/sh
case "$0" in
  *ffprobe*)
    exit 1;;  # probe unavailable → no stream map (status-quo selection)
esac
exit 0  # "successful" ffmpeg run that writes nothing
"#;
        let path = dir.join("ffmpeg-stub.sh");
        std::fs::write(&path, script).unwrap();
        let mut permissions = std::fs::metadata(&path).unwrap().permissions();
        std::os::unix::fs::PermissionsExt::set_mode(&mut permissions, 0o755);
        std::fs::set_permissions(&path, permissions).unwrap();
        let runner = FfmpegTrickplayRunner::with_executable(
            path.to_string_lossy().into_owned(),
            10,
            320,
            180,
            10,
            3,
            0,
            0,
            HwAccel::None,
            0,
        );
        let input = dir.join("in.mkv");
        std::fs::write(&input, b"fake").unwrap();
        let output = dir.join("sprite.jpg");

        let err = runner
            .generate_sprite_with_codec(&input, &output, 76, Some("hevc"))
            .await
            .expect_err("no output file must fail generation");
        assert!(
            err.to_string().contains("no sprite file"),
            "error names the empty output: {err}"
        );
    }

    // ── Part 2: runtime circuit-breaker ───────────────────────────────────

    #[tokio::test]
    async fn runner_degrades_after_first_hwaccel_failure_and_skips_next() {
        let _guard = crate::SUBPROCESS_TEST_LOCK.lock().await;
        let dir = test_tmp("breaker");
        let log = dir.join("log");
        let stub = write_stub_ffmpeg(&dir, &log, "fail");
        let runner = FfmpegTrickplayRunner::with_executable(
            stub,
            10,
            320,
            180,
            10,
            3,
            1,
            1,
            HwAccel::Vaapi,
            0,
        );
        let input = dir.join("in.mkv");
        let out1 = dir.join("out1.jpg");
        std::fs::write(&input, b"bytes").unwrap();

        // First item: hwaccel fails → falls back to software, succeeds.
        let first = runner
            .generate_sprite(&input, &out1, 1)
            .await
            .expect("generates");
        assert!(!first, "first item falls back to software decode");
        assert!(
            runner.is_degraded(),
            "breaker flips after the first failure"
        );

        // Second item: breaker is open → NO hwaccel attempt, straight to
        // software.
        let out2 = dir.join("out2.jpg");
        let second = runner
            .generate_sprite(&input, &out2, 1)
            .await
            .expect("generates");
        assert!(!second);

        // Only the first item ever attempted hwaccel.
        let hwaccel_calls = read_log(&log).iter().filter(|c| *c == "hwaccel").count();
        assert_eq!(
            hwaccel_calls, 1,
            "exactly one hwaccel attempt across all items"
        );
    }

    #[tokio::test]
    async fn runner_reset_rearms_the_circuit_breaker() {
        let _guard = crate::SUBPROCESS_TEST_LOCK.lock().await;
        let dir = test_tmp("breaker_reset");
        let log = dir.join("log");
        let stub = write_stub_ffmpeg(&dir, &log, "fail");
        let runner = FfmpegTrickplayRunner::with_executable(
            stub,
            10,
            320,
            180,
            10,
            3,
            1,
            1,
            HwAccel::Vaapi,
            0,
        );
        let input = dir.join("in.mkv");
        let out = dir.join("out.jpg");
        std::fs::write(&input, b"bytes").unwrap();
        runner
            .generate_sprite(&input, &out, 1)
            .await
            .expect("generates");
        assert!(runner.is_degraded());
        // Device/config change → the orchestrator re-probes and re-arms.
        assert!(runner.reset_degraded(), "reset re-arms a degraded breaker");
        assert!(!runner.is_degraded());
        // Reset when already graded is a no-op (returns false).
        assert!(!runner.reset_degraded());
    }

    #[tokio::test]
    async fn slow_hwaccel_exceeding_budget_degrades_the_pipeline() {
        let _guard = crate::SUBPROCESS_TEST_LOCK.lock().await;
        // The pathological-slowness guard: a hwaccel job that *succeeds* but
        // runs past the budget still fails closed (the AMD/VAAPI case —
        // unusably slow, not hard-failing).
        let dir = test_tmp("breaker_slow");
        let log = dir.join("log");
        // "slow" hwaccel sleeps 2s; a 1s budget is exceeded.
        let stub = write_stub_ffmpeg(&dir, &log, "slow");
        let runner = FfmpegTrickplayRunner::with_executable(
            stub,
            10,
            320,
            180,
            10,
            3,
            1,
            1,
            HwAccel::Vaapi,
            0,
        )
        .with_hwaccel_time_budget(1);
        let input = dir.join("in.mkv");
        let out = dir.join("out.jpg");
        std::fs::write(&input, b"bytes").unwrap();

        let result = runner
            .generate_sprite(&input, &out, 1)
            .await
            .expect("generates");
        assert!(result, "the slow hwaccel attempt returned Ok(true)");
        assert!(
            runner.is_degraded(),
            "a slow-but-completing hwaccel job degrades the pipeline"
        );
    }

    #[tokio::test]
    async fn zero_budget_disables_the_slowness_guard() {
        let _guard = crate::SUBPROCESS_TEST_LOCK.lock().await;
        // `with_hwaccel_time_budget(0)` = "never degrade on slowness" — the
        // slow hwaccel completes and, even past a would-be budget, the
        // breaker must NOT flip (hard errors still degrade).
        let dir = test_tmp("breaker_budget0");
        let log = dir.join("log");
        let stub = write_stub_ffmpeg(&dir, &log, "slow");
        let runner = FfmpegTrickplayRunner::with_executable(
            stub,
            10,
            320,
            180,
            10,
            3,
            1,
            1,
            HwAccel::Vaapi,
            0,
        )
        .with_hwaccel_time_budget(0);
        let input = dir.join("in.mkv");
        let out = dir.join("out.jpg");
        std::fs::write(&input, b"bytes").unwrap();

        let result = runner
            .generate_sprite(&input, &out, 1)
            .await
            .expect("generates");
        assert!(result);
        assert!(
            !runner.is_degraded(),
            "budget 0 disables the slowness guard (no slowness-induced degrade)"
        );
    }

    #[tokio::test]
    async fn degraded_runner_stays_degraded_when_device_set_is_unchanged() {
        let _guard = crate::SUBPROCESS_TEST_LOCK.lock().await;
        // Part 2.2: a degraded breaker must NOT re-arm per item — it only
        // re-probes when the device set actually changed. In this sandbox
        // `/dev/dri` is absent and no NVIDIA device exists, so the live
        // fingerprint equals the one recorded at degrade → the runner stays
        // on software. (A real device change + successful re-probe needs a
        // GPU and is covered by `can_attempt_hw`'s code path.)
        let dir = test_tmp("breaker_device");
        let log = dir.join("log");
        let stub = write_stub_ffmpeg(&dir, &log, "fail");
        let runner = FfmpegTrickplayRunner::with_executable(
            stub,
            10,
            320,
            180,
            10,
            3,
            1,
            1,
            HwAccel::Vaapi,
            0,
        );
        let input = dir.join("in.mkv");
        std::fs::write(&input, b"bytes").unwrap();
        let out = dir.join("out.jpg");
        runner
            .generate_sprite(&input, &out, 1)
            .await
            .expect("generates");
        assert!(runner.is_degraded());

        // Second item with the same device set must still skip hwaccel.
        let out2 = dir.join("out2.jpg");
        let second = runner
            .generate_sprite(&input, &out2, 1)
            .await
            .expect("generates");
        assert!(!second);
        let hwaccel_calls = read_log(&log).iter().filter(|c| *c == "hwaccel").count();
        assert_eq!(
            hwaccel_calls, 1,
            "no re-probe when the device set is unchanged"
        );

        // Calling can_attempt_hw with no device change stays false (degraded).
        assert!(!runner.can_attempt_hw().await);
    }

    #[tokio::test]
    async fn auto_heal_reprobes_after_grace_even_with_unchanged_device() {
        let _guard = crate::SUBPROCESS_TEST_LOCK.lock().await;
        // B1: with the recovery grace configured, a degraded breaker re-probes
        // after the grace elapses even when the device set never changed — so
        // a one-off driver/GPU hiccup can't stick trickplay on software
        // forever. The stub still fails, so the re-probe fails and the breaker
        // re-opens (the grace window restarts).
        let dir = test_tmp("breaker_autoheal");
        let log = dir.join("log");
        let stub = write_stub_ffmpeg(&dir, &log, "fail");
        let runner = FfmpegTrickplayRunner::with_executable(
            stub,
            10,
            320,
            180,
            10,
            3,
            1,
            1,
            HwAccel::Vaapi,
            0,
        )
        .with_hwaccel_recovery_grace(Duration::from_millis(50));
        let input = dir.join("in.mkv");
        std::fs::write(&input, b"bytes").unwrap();

        // Item 1: hwaccel fails → degrade → software fallback.
        runner
            .generate_sprite(&input, &dir.join("out1.jpg"), 1)
            .await
            .expect("generates");
        assert!(runner.is_degraded());

        // Item 2 (same device set, within the grace): no re-probe.
        runner
            .generate_sprite(&input, &dir.join("out2.jpg"), 1)
            .await
            .expect("generates");
        let hwaccel_calls = || read_log(&log).iter().filter(|c| *c == "hwaccel").count();
        assert_eq!(hwaccel_calls(), 1, "within grace: no re-probe");

        // Past the grace: the next item re-probes (unchanged device set).
        tokio::time::sleep(Duration::from_millis(120)).await;
        runner
            .generate_sprite(&input, &dir.join("out3.jpg"), 1)
            .await
            .expect("generates");
        assert_eq!(
            hwaccel_calls(),
            3,
            "after the grace: exactly one re-probe attempt, unchanged device \
             (item-1 generation attempt + 2 codec decode steps)"
        );
        assert!(
            runner.is_degraded(),
            "failed re-probe re-opens the breaker (grace restarts)"
        );
    }

    #[tokio::test]
    async fn auto_heal_rearms_and_retries_hwaccel_after_grace() {
        let _guard = crate::SUBPROCESS_TEST_LOCK.lock().await;
        // B1 happy path: a stub that fails the FIRST hwaccel call then
        // succeeds. After the recovery grace, the runner re-probes, the probe
        // passes, the breaker re-arms, and the next item runs on hwaccel
        // again.
        let dir = test_tmp("breaker_autoheal_ok");
        let log = dir.join("log");
        let script = format!(
            r#"#!/bin/sh
out=""
for a in "$@"; do out="$a"; done
case "$*" in
  *-hwaccel*)
    echo "hwaccel" >> "{log}"
    if [ -f "{dir}/failed-once" ]; then echo "Decode to surface" >&2; touch "$out"; exit 0; fi
    touch "{dir}/failed-once"
    echo "os_same_file_description" >&2; exit 1;;
  *)
    echo "other" >> "{log}"
    touch "$out"
    exit 0;;
esac
"#,
            log = log.display(),
            dir = dir.display()
        );
        let stub = dir.join("ffmpeg-flaky.sh");
        std::fs::write(&stub, script).unwrap();
        let mut perms = std::fs::metadata(&stub).unwrap().permissions();
        std::os::unix::fs::PermissionsExt::set_mode(&mut perms, 0o755);
        std::fs::set_permissions(&stub, perms).unwrap();

        let runner = FfmpegTrickplayRunner::with_executable(
            stub.to_string_lossy().into_owned(),
            10,
            320,
            180,
            10,
            3,
            1,
            1,
            HwAccel::Vaapi,
            0,
        )
        .with_hwaccel_recovery_grace(Duration::from_millis(50));
        let input = dir.join("in.mkv");
        std::fs::write(&input, b"bytes").unwrap();

        // Item 1: first hwaccel call fails → degrade → software fallback.
        let first = runner
            .generate_sprite(&input, &dir.join("out1.jpg"), 1)
            .await
            .expect("generates");
        assert!(!first, "first item falls back to software");
        assert!(runner.is_degraded());

        // Item 2 (within grace): stays on software.
        let second = runner
            .generate_sprite(&input, &dir.join("out2.jpg"), 1)
            .await
            .expect("generates");
        assert!(!second);
        assert_eq!(
            read_log(&log).iter().filter(|c| *c == "hwaccel").count(),
            1,
            "within grace: no re-probe"
        );

        // Past the grace: re-probe passes → re-armed → hwaccel runs again.
        tokio::time::sleep(Duration::from_millis(120)).await;
        let third = runner
            .generate_sprite(&input, &dir.join("out3.jpg"), 1)
            .await
            .expect("generates");
        assert!(third, "after the grace, hwaccel is retried and succeeds");
        assert!(
            !runner.is_degraded(),
            "successful re-probe re-arms the breaker"
        );
    }
}
