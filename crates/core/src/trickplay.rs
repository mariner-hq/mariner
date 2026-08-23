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

use std::path::Path;

use async_trait::async_trait;
use thiserror::Error;

/// The ffmpeg binary name resolved from `PATH` by default.
pub const FFMPEG: &str = "ffmpeg";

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

    /// Validate that the selected hwaccel is available on this machine.
    /// Includes device-specific flags (`-vaapi_device`, etc.) so the probe
    /// matches the actual generation command.
    pub async fn validate(&self, ffmpeg: &str, device: u32) -> Result<(), String> {
        if matches!(self, HwAccel::None) {
            return Ok(());
        }
        let hwaccel_flag = self.ffmpeg_flag();
        let mut cmd = tokio::process::Command::new(ffmpeg);
        cmd.arg("-hide_banner").arg("-hwaccel").arg(hwaccel_flag);
        for flag in &self.extra_flags(device) {
            cmd.arg(flag);
        }
        let output = cmd
            .arg("-f")
            .arg("lavfi")
            .arg("-i")
            .arg("testsrc")
            .arg("-frames:v")
            .arg("1")
            .arg("-f")
            .arg("null")
            .arg("-")
            .output()
            .await
            .map_err(|e| format!("failed to run ffmpeg hwaccel probe: {e}"))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(format!(
                "hwaccel '{}' is not available on this machine: {}",
                hwaccel_flag,
                stderr.trim()
            ));
        }
        Ok(())
    }

    /// The ffmpeg `-hwaccel` flag value.
    fn ffmpeg_flag(&self) -> &str {
        match self {
            HwAccel::None => unreachable!(),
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

    /// Whether this runner is configured to use hardware acceleration.
    fn uses_hwaccel(&self) -> bool;
}

/// Default [`TrickplayRunner`]: resolves `ffmpeg` from `PATH`.
#[derive(Debug, Clone)]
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
    /// Runtime config store — when present, the hot `trickplay.jpeg_quality`
    /// override is read for every generation job.
    config_store: Option<std::sync::Arc<crate::config_store::ConfigStore>>,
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
            config_store: None,
        }
    }

    /// Attach the runtime config store — enables the hot jpeg-quality
    /// override. Called from the binary crate.
    pub fn with_config_store(
        mut self,
        store: std::sync::Arc<crate::config_store::ConfigStore>,
    ) -> Self {
        self.config_store = Some(store);
        self
    }

    /// The effective jpeg quality at this moment: the hot DB override when
    /// present, otherwise the construction-time value.
    pub fn effective_jpeg_quality(&self) -> u32 {
        if let Some(store) = &self.config_store {
            if let Some(def) = crate::config::find_setting_def("trickplay.jpeg_quality") {
                if let Some(q) = store.get(def).as_u64() {
                    return q as u32;
                }
            }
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
        if let Some(store) = &self.config_store {
            if let Some(def) = crate::config::find_setting_def(key) {
                if let Some(v) = store.get(def).as_u64() {
                    return v as u32;
                }
            }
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
            config_store: None,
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
        if self.hwaccel.is_active() {
            match generate_sprite_with_ffmpeg(self, input, output_path, tile_rows).await {
                Ok(()) => return Ok(true),
                Err(e) => {
                    tracing::warn!(
                        path = %input.display(),
                        hwaccel = ?self.hwaccel,
                        error = %e,
                        "hwaccel sprite generation failed — retrying with software decode"
                    );
                    // Fall through to software-only retry.
                }
            }
        }
        // Software path (or fallback): create a software-only copy and run.
        let sw_runner = Self {
            hwaccel: HwAccel::None,
            ..self.clone()
        };
        generate_sprite_with_ffmpeg(&sw_runner, input, output_path, tile_rows).await?;
        Ok(false)
    }

    fn uses_hwaccel(&self) -> bool {
        self.hwaccel.is_active()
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

    // Decode only keyframes. `fps=1/N` in the filter graph discards most
    // decoded frames, but ffmpeg still decodes and scales EVERY input frame to
    // find them — for a 2h film that's ~200k frames just to keep ~600. That
    // full pass is the dominant cost (a single sprite took ~284s). Skipping
    // non-keyframes (~1-2/sec of encoded video) cuts the decode set by 20-30x
    // while still sampling one thumbnail per interval, so sprite generation
    // drops to a few seconds. (Note: `-skip_frame nokey` needs software
    // decode — hardware hwaccel below degrades to this faster keyframe path.)
    cmd.arg("-skip_frame").arg("nokey");

    // Inject hwaccel flags before `-i` when hardware decode is active.
    if runner.hwaccel.is_active() {
        cmd.arg("-hwaccel").arg(runner.hwaccel.ffmpeg_flag());
        for flag in &runner.hwaccel.extra_flags(runner.hwaccel_device) {
            cmd.arg(flag);
        }
    }

    cmd.arg("-i")
        .arg(input.as_os_str())
        .arg("-vf")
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
/// `[{ "t": seconds, "x": px, "y": px }, ...]` mapping each frame index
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
pub enum TrickplayError {
    /// Failed to spawn the ffmpeg process.
    #[error("failed to spawn ffmpeg: {0}")]
    SpawnError(String),

    /// ffmpeg ran but returned a non-zero exit code.
    #[error("ffmpeg generation failed for {path}: {stderr}")]
    GenerationFailed { path: String, stderr: String },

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
}
