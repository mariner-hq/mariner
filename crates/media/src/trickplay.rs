//! Trickplay thumbnail sprites: sample frames at a fixed interval and tile them
//! into one JPEG with ffmpeg. The timestamp → grid position manifest is computed
//! from the generation parameters, so no manifest file is needed.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use thiserror::Error;

/// Source of hot-reloadable trickplay overrides, looked up per access so a changed
/// value takes effect on the next generation job.
pub trait TrickplayOverrideSource: Send + Sync {
    fn get_u32(&self, key: &str) -> Option<u32>;
}

pub const FFMPEG: &str = "ffmpeg";

const HW_GRADED: u8 = 0;
const HW_DEGRADED: u8 = 1;

/// Per-job hwaccel time budget: the AMD/VAAPI outage takes 100-200 s vs seconds
/// for software, so 60 s is well clear of a healthy job.
const DEFAULT_HWACCEL_TIME_BUDGET_SECS: u64 = 60;

/// How long the breaker stays degraded before re-probing even with an unchanged
/// device set, so a transient hiccup cannot stick it on software forever. `0` disables.
const DEFAULT_HWACCEL_RECOVERY_GRACE_SECS: u64 = 900;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HwAccel {
    None,
    Nvenc,
    Vaapi,
    VideoToolbox,
    Qsv,
    Vulkan,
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

    /// Probe cap for the encode + decode steps, so a hung GPU/driver cannot stall
    /// startup.
    const PROBE_TIMEOUT: Duration = Duration::from_secs(8);

    /// Validate the selected hwaccel by decoding a REAL encoded stream (the runtime
    /// path, where driver DRM-fd failures live): encode a tiny H.264 clip with
    /// libx264, then decode it with the exact runtime flags. Catches stable boot-time
    /// failure and fails closed to software; per-file quirks are the runtime breaker's job.
    pub async fn validate(&self, ffmpeg: &str, device: u32) -> Result<(), String> {
        if matches!(self, HwAccel::None) {
            return Ok(());
        }
        let hwaccel_flag = self.ffmpeg_flag();

        // Probe both H.264 and HEVC Main-10: a decoder that engages for H.264 but
        // silently falls back on 10-bit HEVC must not claim hardware.
        let mut first_error: Option<String> = None;
        for (label, encoded) in [
            ("h264", encode_probe_clip(ffmpeg).await),
            ("hevc", encode_hevc_probe_clip(ffmpeg).await),
        ] {
            let clip = match encoded {
                Ok(clip) => clip,
                Err(e) => {
                    if label == "hevc" {
                        // libx265 is missing from some static builds; a missing encoder is
                        // un-runnable, not a hwaccel failure, so skip and let H.264 decide.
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

    /// Probe whether this device can hardware-decode ONE codec, same shape as
    /// `validate` but per codec: a device that cannot decode AV1 still gets the
    /// h264/hevc verdict. The HLS GPU-ladder gate uses it. Returns `Ok` when there is
    /// nothing to probe; a failed clip encode counts as "cannot verify" (false).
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

    /// Decode the probe clip with this mechanism's runtime hwaccel flags; `Ok` or the
    /// trimmed stderr. `hw_output` requests device surfaces (VAAPI), so a codec the
    /// device cannot surface-decode hard-fails instead of silently auto-downloading:
    /// the auto-download form false-positived for AV1 on VCN-2.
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
        // The clips are 1s synthetic sources, and `-skip_frame nokey` makes the
        // static build decode ZERO AV1 frames (NAS-verified), which would falsely
        // fail the gate.
        args.extend([
            "-i".into(),
            clip.to_string_lossy().into_owned(),
            "-f".into(),
            "null".into(),
            "-".into(),
        ]);
        match self {
            // The engagement marker is verified for VAAPI (ffmpeg 9.0.1); others keep
            // exit-0 semantics until their markers are verified.
            HwAccel::Vaapi => run_decode_probe(ffmpeg, &args, Self::PROBE_TIMEOUT).await,
            _ => run_probe(ffmpeg, &args, Self::PROBE_TIMEOUT).await,
        }
    }

    /// The `-hwaccel_output_format` value that keeps frames on the device, where the
    /// runtime shape is surface decode (VAAPI).
    fn hw_output_format(&self) -> Option<&str> {
        match self {
            HwAccel::Vaapi => Some("vaapi"),
            _ => None,
        }
    }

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

    /// Extra args after `-hwaccel <flag>`. No `-hwaccel_output_format`: the filter
    /// chain expects CPU frames, so frames are auto-downloaded after decode.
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

/// Encode the tiny H.264 probe clip and return its path. Always software libx264;
/// hwaccel applies on decode.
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
            // A killed encode can leave a partial file; remove it so a failed probe
            // leaks nothing.
            let _ = tokio::fs::remove_file(&clip).await;
            Err(format!("failed to encode hwaccel probe clip: {e}"))
        }
    }
}

/// Encode the tiny HEVC Main-10 clip (10-bit yuv420p10le, the library's actual profile).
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

/// Encode the tiny 10-bit AV1 probe clip with software libaom-av1. It is 10-bit
/// because HLS AV1 sessions are always 10-bit (the client routes >8-bit to HLS), and
/// probing 8-bit over-claimed on VCN-2: it surface-decodes 8-bit but fails 10-bit,
/// which armed the GPU ladder for every 10-bit session.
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

/// A unique temp clip path under a private per-process dir (0700), so no other host
/// user can pre-place a symlink at it (closes the /tmp TOCTOU). The counter keeps
/// names unique even when probe tests race on the same tick.
static PROBE_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn probe_clip_path() -> PathBuf {
    let root = std::env::temp_dir().join(format!("mariner-hwprobe-{}", std::process::id()));
    // Create the private dir (idempotent); failure surfaces through the caller.
    let _ = std::fs::create_dir_all(&root);
    // 0700 so only this user can write inside, closing the cross-user /tmp TOCTOU on
    // the probe output path.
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

/// Run one probe step with a timeout; the trimmed stderr on non-zero exit.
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
/// marker: an ffmpeg that silently falls back still exits 0, while VAAPI logs
/// `Decode to surface` for every frame it really decodes.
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

/// Generates a sprite sheet, abstracted so the service can be tested without ffmpeg on `PATH`.
#[async_trait]
pub trait TrickplayRunner: Send + Sync {
    /// Generate a sprite; `tile_rows` is the only per-item parameter (it depends on
    /// duration). Returns whether hardware decode was used.
    async fn generate_sprite(
        &self,
        input: &Path,
        output_path: &Path,
        tile_rows: u32,
    ) -> Result<bool, TrickplayError>;

    /// Generate with an explicit probed codec. Needed because some files embed an MJPEG
    /// cover as the first video stream, and ffmpeg's "best video" pick would produce an
    /// empty sprite.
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
    /// Concurrent jobs in the pool, used only to divide cores when thread counts are
    /// auto (0), so N decodes do not each claim every core.
    pool_parallelism: usize,
    /// Hot-reloadable overrides, injected by the composition root so media stays free
    /// of the config store.
    overrides: Option<std::sync::Arc<dyn TrickplayOverrideSource>>,
    /// Shared breaker state (`HW_GRADED` / `HW_DEGRADED`), so one hwaccel failure
    /// sends every later item straight to software.
    degraded: Arc<AtomicU8>,
    /// Device-set fingerprint at degrade time, so a hot-plug or substitution can
    /// re-arm the breaker.
    degraded_device: Arc<std::sync::Mutex<String>>,
    /// When the degrade happened: after `hwaccel_recovery_grace` the breaker re-probes
    /// even with an unchanged device set.
    degraded_at: Arc<std::sync::Mutex<Option<std::time::Instant>>>,
    hwaccel_recovery_grace: Duration,
    /// Per-job wall-clock budget; a job at or beyond it is pathologically slow and
    /// degrades the pipeline.
    hwaccel_time_budget: Duration,
}

impl FfmpegTrickplayRunner {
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

    /// Attach the hot-override source, enabling the jpeg-quality and geometry overrides.
    pub fn with_overrides(
        mut self,
        overrides: std::sync::Arc<dyn TrickplayOverrideSource>,
    ) -> Self {
        self.overrides = Some(overrides);
        self
    }

    /// Per-job hwaccel budget; a job at or beyond it degrades to software. `0`
    /// disables the slowness guard.
    pub fn with_hwaccel_time_budget(mut self, secs: u64) -> Self {
        self.hwaccel_time_budget = if secs == 0 {
            // 0 = never degrade on slowness (still degrade on hard errors).
            Duration::from_secs(u64::MAX)
        } else {
            Duration::from_secs(secs)
        };
        self
    }

    /// How long the breaker stays degraded before re-probing and re-arming. `0`
    /// disables auto-heal.
    pub fn with_hwaccel_recovery_grace(mut self, grace: Duration) -> Self {
        self.hwaccel_recovery_grace = grace;
        self
    }

    /// True when the circuit-breaker has degraded this pipeline to software.
    pub fn is_degraded(&self) -> bool {
        self.degraded.load(Ordering::Relaxed) == HW_DEGRADED
    }

    /// Reset the breaker; returns the prior state.
    pub fn reset_degraded(&self) -> bool {
        self.degraded
            .compare_exchange(HW_DEGRADED, HW_GRADED, Ordering::Relaxed, Ordering::Relaxed)
            .is_ok()
    }

    /// Mark degraded: true (and a one-time warn) only for the first degrade. Records
    /// the device fingerprint so a later device change re-arms the breaker (the async
    /// caller computes it, so no blocking fs here).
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

    /// Whether this item may attempt hardware decode. With the breaker open, a changed
    /// device fingerprint or the recovery grace re-arms and re-probes; otherwise stay
    /// on software.
    async fn can_attempt_hw(&self) -> bool {
        if !self.is_degraded() {
            return true;
        }
        // Degraded: re-check the device set once per item (not per frame), off the
        // executor.
        let live = crate::hardware::device_fingerprint().await;
        let recorded = self
            .degraded_device
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if !recorded.is_empty() && live == recorded {
            // Unchanged device set: auto-heal after the recovery grace, so a transient
            // hiccup does not stick on software.
            let grace_elapsed = self
                .degraded_at
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .is_some_and(|t| t.elapsed() >= self.hwaccel_recovery_grace);
            if !grace_elapsed {
                return false;
            }
        }
        // Changed device set or grace elapsed: re-arm and re-probe once. A failed
        // re-probe re-opens the breaker and restarts the grace.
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

    /// Effective jpeg quality: hot override, else the construction-time value.
    pub fn effective_jpeg_quality(&self) -> u32 {
        if let Some(overrides) = &self.overrides
            && let Some(q) = overrides.get_u32("trickplay.jpeg_quality")
        {
            return q;
        }
        self.jpeg_quality
    }

    pub fn effective_interval_seconds(&self) -> u32 {
        self.effective_u32("trickplay.interval_seconds", self.interval_seconds)
    }

    pub fn effective_thumb_width(&self) -> u32 {
        self.effective_u32("trickplay.thumb_width", self.thumb_width)
    }

    pub fn effective_thumb_height(&self) -> u32 {
        self.effective_u32("trickplay.thumb_height", self.thumb_height)
    }

    pub fn effective_tile_columns(&self) -> u32 {
        self.effective_u32("trickplay.tile_columns", self.tile_columns)
    }

    /// Effective decode thread count. Auto (0) divides the host's cores across
    /// concurrent jobs instead of each claiming every core.
    pub fn effective_ffmpeg_threads(&self) -> u32 {
        let explicit = self.effective_u32("trickplay.ffmpeg_threads", self.ffmpeg_threads);
        if explicit > 0 {
            explicit
        } else {
            self.effective_auto_threads()
        }
    }

    /// Effective filter thread count, same auto resolution — the filter chain is tiny.
    pub fn effective_filter_threads(&self) -> u32 {
        let explicit = self.effective_u32("trickplay.filter_threads", self.filter_threads);
        if explicit > 0 {
            explicit
        } else {
            self.effective_auto_threads()
        }
    }

    /// Auto thread budget: cores divided across concurrent jobs, floored at 1 and
    /// capped at 4, so jobs x threads stays within the host.
    fn effective_auto_threads(&self) -> u32 {
        let cores = std::thread::available_parallelism()
            .map(|n| n.get() as u32)
            .unwrap_or(1);
        auto_threads_for(cores, self.pool_parallelism)
    }

    /// One hot u32 override, falling back to the construction-time value.
    fn effective_u32(&self, key: &str, fallback: u32) -> u32 {
        if let Some(overrides) = &self.overrides
            && let Some(v) = overrides.get_u32(key)
        {
            return v;
        }
        fallback
    }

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
            // Test constructor: no pool sizing, so auto threading assumes one job.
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
            // Map the stream matching the probe codec: an embedded MJPEG cover would
            // win ffmpeg's "best video" pick and yield an empty sprite.
            Some(codec) => self.resolve_video_stream(input, codec).await,
            None => None,
        };
        let is_av1 = video_codec.is_some_and(|c| c.eq_ignore_ascii_case("av1"));
        // Keyframe-only decode is the 20-30x win, but some AV1 files are keyframe-less
        // (av1an remuxes): dav1d then decodes zero frames and exits 0 with no sprite,
        // so retry once with a full decode. Non-AV1 keeps one attempt.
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
    /// The breaker + hwaccel/software fallback body shared by both generate entry points.
    async fn generate_sprite_impl(
        &self,
        input: &Path,
        output_path: &Path,
        tile_rows: u32,
        stream_map: Option<usize>,
        skip_keyframes: bool,
    ) -> Result<bool, TrickplayError> {
        // Breaker: once degraded, skip hwaccel unless the device set changed (then
        // re-arm and re-probe once). The first degrade warns; later items are silent.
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
                    // A hwaccel job that succeeds but exceeds the budget is still
                    // unusable (AMD/VAAPI), so fail closed.
                    if start.elapsed() >= self.hwaccel_time_budget {
                        self.degrade(
                            "hwaccel generation exceeded the time budget",
                            &crate::hardware::device_fingerprint().await,
                        );
                    }
                    // The decode read the whole file; drop its pages so a full-library
                    // pass does not leave multi-GB of counted cache.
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
        // Software path: a clone keeps the shared breaker state.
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
        // The failed software retry may still have read most of the file, so drop its
        // pages too.
        crate::util::drop_file_page_cache(input);
        result?;
        Ok(false)
    }

    /// Header-only ffprobe for the video stream whose codec matches; `None` means
    /// fall back to ffmpeg's default selection.
    async fn resolve_video_stream(&self, input: &Path, codec: &str) -> Option<usize> {
        // ffprobe sits next to this runner's ffmpeg; a test stub path yields `None`
        // and no map.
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

/// Run ffmpeg to produce a tiled sprite. Config lives on the runner; only `input`,
/// `output_path`, and `tile_rows` vary per item. `format=yuvj420p` forces full-range
/// JPEG: a limited-range source trips the mjpeg encoder with "Non full-range YUV"
/// and leaves a zero-frame sprite.
async fn generate_sprite_with_ffmpeg(
    runner: &FfmpegTrickplayRunner,
    input: &Path,
    output_path: &Path,
    tile_rows: u32,
    stream_map: Option<usize>,
    skip_keyframes: bool,
) -> Result<(), TrickplayError> {
    // Geometry is hot: read effective values so a settings change applies to the next
    // job.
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

    // Keyframe-only decode is the 20-30x win: `fps=1/N` discards most frames, but
    // ffmpeg still decodes and scales every input frame to find them. `-skip_frame
    // nokey` needs software decode; AV1's keyframe-less fallback is handled by the
    // caller.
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

    // Map the video stream the caller resolved instead of letting ffmpeg pick "best"
    // by resolution (a cover track would win and decode to nothing). The index is the
    // stream's ABSOLUTE file index, so the map is `0:{idx}` — not the per-type
    // `0:v:{idx}`, which matches nothing when the video is not among the first N streams.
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

    // Exit 0 with no output file means the selected stream yielded zero frames (a
    // still/cover track). Fail loudly instead of storing a phantom row that 404s and
    // re-triggers self-heal; the hwaccel arm falls through to the software retry, which
    // re-checks.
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

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct TrickplayFrame {
    #[serde(rename = "t")]
    pub timestamp: f64,
    #[serde(rename = "x")]
    pub x: u32,
    #[serde(rename = "y")]
    pub y: u32,
}

/// Build the manifest JSON: a pure array of `{ t, x, y }` mapping each frame index to
/// its timestamp and grid position. `frame_count` comes from `ceil(duration / interval)`.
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

pub fn manifest_to_json(frames: &[TrickplayFrame]) -> Result<String, TrickplayError> {
    serde_json::to_string(frames).map_err(|e| TrickplayError::ManifestError(e.to_string()))
}

#[derive(Error, Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum TrickplayError {
    #[error("failed to spawn ffmpeg: {0}")]
    SpawnError(String),

    #[error("ffmpeg generation failed for {path}: {stderr}")]
    GenerationFailed {
        path: String,
        stderr: String,
        /// Exit 0 but no sprite: the stream decoded zero frames, distinct from a nonzero
        /// exit so callers can retry differently.
        empty_output: bool,
    },

    #[error("manifest serialization error: {0}")]
    ManifestError(String),
}

/// Rows needed for `frame_count` at `tile_columns`, rounding up so a partial last row
/// still counts.
pub fn tile_rows(frame_count: u32, tile_columns: u32) -> u32 {
    frame_count.div_ceil(tile_columns)
}

/// Per-job thread budget when auto (0): cores divided across concurrent jobs, floored
/// at 1 and capped at 4 (bounds memory per decode thread).
pub fn auto_threads_for(cores: u32, jobs: usize) -> u32 {
    (cores / jobs.max(1) as u32).clamp(1, 4)
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn auto_threads_divides_cores_across_jobs() {
        // The reported outage config: 16 cores / 10 jobs = 1 thread each.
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

    /// Unique per-call temp dir via an atomic counter (never the thread name, which
    /// may be unset) so two tests cannot share a stub path and hit ETXTBSY.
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

    /// Stub ffmpeg: logs every call, fails/succeeds/slows on `-hwaccel` per
    /// `hwaccel_behavior`, and otherwise touches the output path.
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

    /// Stub that logs the full argument line, for asserting the probe's arg shape
    /// (surface format on the codec probe, absent on `validate`).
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
        // The probe must exercise both the encode and decode steps.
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
        // The amdgpu `os_same_file_description` case: the hwaccel decode fails, so the
        // probe fails closed before any item work.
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
        // The codec probe must request device surfaces (`-hwaccel_output_format
        // vaapi`); the auto-download form false-positived for AV1 on VCN-2.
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
        // A still MJPEG cover first: ffmpeg's "best video" pick would take it and
        // produce an EMPTY sprite, so the runner maps the absolute file index (`0:5`),
        // not the per-type `0:v:5`.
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
        // The runner derives ffprobe from the ffmpeg path, so the stub exists under
        // both names.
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
        // The AV1 path must ATTEMPT keyframe-only decode first.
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
        // Some real AV1 files are keyframe-less (av1an remuxes), so keyframe-only
        // decodes zero frames and exits 0; the AV1 path retries once with a full decode.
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
        // Exit 0 with no output file (a still cover or a keyframe-less stream) must
        // fail, so the silent empty sprite becomes a logged failure instead of a DB row
        // that 404s forever.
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

        // Second item: breaker open, so no hwaccel attempt.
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
        // A hwaccel job that succeeds but runs past the budget still fails closed
        // (AMD/VAAPI is unusably slow).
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
        // Budget 0 = never degrade on slowness; hard errors still degrade.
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
        // A degraded breaker must not re-arm per item: it re-probes only on a
        // device-set change. This sandbox has no GPU, so the fingerprint is unchanged.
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

    // Keep the normal grace during real subprocess work: even one software
    // fallback can take longer than a short test timer on a loaded runner.
    fn expire_recovery_grace(runner: &FfmpegTrickplayRunner) {
        let mut degraded_at = runner.degraded_at.lock().unwrap();
        let start = degraded_at.as_mut().expect("breaker recorded degradation");
        *start -= runner.hwaccel_recovery_grace;
    }

    #[tokio::test]
    async fn auto_heal_reprobes_after_grace_even_with_unchanged_device() {
        let _guard = crate::SUBPROCESS_TEST_LOCK.lock().await;
        // With a recovery grace, a degraded breaker re-probes after it even without a
        // device change, so a one-off hiccup cannot stick on software; the stub still
        // fails, so the breaker re-opens.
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
        );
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
        expire_recovery_grace(&runner);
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
        // Happy path: the stub fails the first hwaccel call then succeeds, so after the
        // grace the probe passes and the breaker re-arms.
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
        );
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
        expire_recovery_grace(&runner);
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
