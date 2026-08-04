//! Trickplay thumbnail sprite generation via ffmpeg (MAR-044).
//!
//! Takes a video file, samples frames at a fixed interval, and composites
//! them into a single JPEG sprite sheet using ffmpeg's `tile` filter. The
//! per-frame manifest (timestamp → grid position) is computed mathematically
//! from the generation parameters — no separate manifest file needed.
//!
//! # Host dependency
//!
//! `ffmpeg` is a required host dependency (already so: MAR-028/030/031).
//! The binary is resolved from `PATH` by default; the executable path is
//! injectable for tests.
//!
//! # Command safety
//!
//! Uses `tokio::process::Command` with explicit argument vectors — no shell,
//! no string interpolation. Same command-construction rule as [`crate::probe`],
//! [`crate::subtitles`], and [`crate::transcode`].
//!
//! # Runtime safety
//!
//! `tokio::process::Command` is async — ADR-016 compliant when called from
//! async contexts.

use std::path::Path;

use async_trait::async_trait;
use thiserror::Error;

/// The ffmpeg binary name resolved from `PATH` by default.
pub const FFMPEG: &str = "ffmpeg";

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
#[allow(clippy::too_many_arguments)]
pub trait TrickplayRunner: Send + Sync {
    /// Generate a sprite sheet JPEG from a video file.
    ///
    /// The output JPEG is written to `output_path`. The manifest is not
    /// produced here — the service builds it from the grid parameters.
    async fn generate_sprite(
        &self,
        input: &Path,
        output_path: &Path,
        interval_seconds: u32,
        thumb_width: u32,
        thumb_height: u32,
        tile_columns: u32,
        tile_rows: u32,
    ) -> Result<(), TrickplayError>;
}

/// Default [`TrickplayRunner`]: resolves `ffmpeg` from `PATH`.
#[derive(Debug, Clone, Default)]
pub struct FfmpegTrickplayRunner {
    ffmpeg: String,
}

impl FfmpegTrickplayRunner {
    /// Create a runner using the default `ffmpeg` binary from `PATH`.
    pub fn new() -> Self {
        Self {
            ffmpeg: FFMPEG.to_owned(),
        }
    }

    /// Create a runner using a specific executable (for tests with stubs).
    pub fn with_executable(ffmpeg: impl Into<String>) -> Self {
        Self {
            ffmpeg: ffmpeg.into(),
        }
    }
}

#[async_trait]
impl TrickplayRunner for FfmpegTrickplayRunner {
    async fn generate_sprite(
        &self,
        input: &Path,
        output_path: &Path,
        interval_seconds: u32,
        thumb_width: u32,
        thumb_height: u32,
        tile_columns: u32,
        tile_rows: u32,
    ) -> Result<(), TrickplayError> {
        generate_sprite_with_ffmpeg(
            &self.ffmpeg,
            input,
            output_path,
            interval_seconds,
            thumb_width,
            thumb_height,
            tile_columns,
            tile_rows,
        )
        .await
    }
}

// ---------------------------------------------------------------------------
// Sprite generation
// ---------------------------------------------------------------------------

/// Run ffmpeg to produce a tiled sprite sheet.
///
/// ffmpeg command (based on real ffmpeg docs, `tile` filter):
///
/// ```text
/// ffmpeg -hide_banner -loglevel error \
///   -i "$INPUT" \
///   -vf "fps=1/$INTERVAL,scale=${W}:${H},tile=${COLS}x${ROWS}" \
///   -q:v 3 -an -vsync vfr \
///   "$OUTPUT"
/// ```
///
/// - `fps=1/N` → one frame every N seconds (fractional fps, e.g. `1/10` = 0.1 fps)
/// - `scale=W:H` → thumbnail dimensions
/// - `tile=COLSxROWS` → grid layout; both dimensions are required by the tile filter
/// - `-q:v 3` → JPEG quality (2-5 is the sweet spot for thumbnails)
/// - `-an` → no audio in the output
/// - `-vsync vfr` → variable frame rate; prevents ffmpeg from duplicating/
///   dropping frames to satisfy a CFR constraint
#[allow(clippy::too_many_arguments)]
async fn generate_sprite_with_ffmpeg(
    ffmpeg: &str,
    input: &Path,
    output_path: &Path,
    interval_seconds: u32,
    thumb_width: u32,
    thumb_height: u32,
    tile_columns: u32,
    tile_rows: u32,
) -> Result<(), TrickplayError> {
    // Build the filter graph: fps + scale + tile.
    let vf = format!(
        "fps=1/{},scale={}:{},tile={}x{}",
        interval_seconds, thumb_width, thumb_height, tile_columns, tile_rows
    );

    let output = tokio::process::Command::new(ffmpeg)
        .arg("-hide_banner")
        .arg("-loglevel")
        .arg("error")
        .arg("-i")
        .arg(input.as_os_str())
        .arg("-vf")
        .arg(&vf)
        .arg("-q:v")
        .arg("3")
        .arg("-an")
        .arg("-vsync")
        .arg("vfr")
        .arg(output_path.as_os_str())
        .output()
        .await
        .map_err(|e| TrickplayError::SpawnError(format!("failed to spawn {ffmpeg}: {e}")))?;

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
