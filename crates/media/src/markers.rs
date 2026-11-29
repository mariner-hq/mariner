//! Marker audio/black-run extraction via `ffmpeg`.
//!
//! The process half of marker detection: decode an audio window to raw PCM,
//! scan a window for black-frame runs (`blackdetect`), and find the last
//! quiet stretch (`silencedetect`). Returns plain data — the pure detection
//! algorithm lives in `mariner-markers`, and the orchestration in
//! `mariner-core`.

use std::path::Path;

use mariner_types::{refine_run_start, BlackRun, START_REFINE_BACK, START_REFINE_GAP};
use thiserror::Error;

/// Errors from a marker extraction subprocess.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum MarkerExtractError {
    /// `ffmpeg` was not found on `PATH`.
    #[error("ffmpeg not found on PATH")]
    FfmpegNotFound,
    /// The audio-window decode failed.
    #[error("ffmpeg extraction failed: {0}")]
    ExtractionFailed(String),
    /// The black-frame scan failed.
    #[error("blackdetect failed: {0}")]
    BlackdetectFailed(String),
    /// The silence scan failed.
    #[error("silencedetect failed: {0}")]
    SilencedetectFailed(String),
}

/// The default ffmpeg-backed extractor.
#[derive(Debug, Clone, Copy, Default)]
pub struct FfmpegMarkerExtractor;

impl FfmpegMarkerExtractor {
    /// Decode `[offset, offset+window)` of the primary (or `audio_track`) audio
    /// stream to mono s16le 8 kHz PCM — the input for the detector.
    pub async fn extract_window(
        &self,
        path: &Path,
        offset: f64,
        window_seconds: u32,
        audio_track: Option<i64>,
    ) -> Result<Vec<u8>, MarkerExtractError> {
        // Explicit by probed stream index when known; `0:a:0` (first audio
        // stream, the platform's primary-audio definition) as the fallback.
        let map = audio_track
            .map(|index| format!("0:{index}"))
            .unwrap_or_else(|| "0:a:0".to_owned());
        let output = tokio::process::Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-ss",
                &offset.to_string(),
                "-t",
                &window_seconds.to_string(),
                "-i",
            ])
            .arg(path)
            .args(["-map", &map, "-ac", "1", "-ar", "8000", "-f", "s16le", "-"])
            .output()
            .await
            .map_err(|e| spawn_error("ffmpeg spawn failed", e))?;
        if !output.status.success() {
            return Err(MarkerExtractError::ExtractionFailed(
                String::from_utf8_lossy(&output.stderr).into_owned(),
            ));
        }
        Ok(output.stdout)
    }

    /// The longest qualifying black-frame run within the window (structural
    /// credits). `None` when no run reaches `min_run_seconds`.
    ///
    /// `pic_th` is the phase-1 existence gate; `refine_pic_th` is the strict
    /// threshold for the backward start-refinement probe.
    #[allow(clippy::too_many_arguments)]
    pub async fn detect_black_run(
        &self,
        path: &Path,
        offset: f64,
        window_seconds: u32,
        scan_fps: f64,
        min_run_seconds: f64,
        pic_th: f64,
        pix_th: f64,
        refine_pic_th: f64,
    ) -> Result<Option<BlackRun>, MarkerExtractError> {
        let output = tokio::process::Command::new("ffmpeg")
            .args([
                "-v",
                "info", // blackdetect reports to stderr at info level
                "-ss",
                &offset.to_string(),
                "-t",
                &window_seconds.to_string(),
                "-skip_frame",
                "nokey", // decoder-level keyframe-only decode (the runtime win)
                "-i",
            ])
            .arg(path)
            .arg("-an")
            .args([
                "-vf",
                &format!(
                    "fps={scan_fps},blackdetect=d={min_run_seconds}:pic_th={pic_th}:pix_th={pix_th}"
                ),
                "-f",
                "null",
                "-",
            ])
            .output()
            .await
            .map_err(|e| spawn_error("ffmpeg spawn failed", e))?;
        if !output.status.success() {
            return Err(MarkerExtractError::BlackdetectFailed(
                String::from_utf8_lossy(&output.stderr).into_owned(),
            ));
        }
        // blackdetect emits `black_start:<t> black_end:<t>` pairs on stderr.
        let stderr = String::from_utf8_lossy(&output.stderr);
        let mut best: Option<BlackRun> = None;
        for line in stderr.lines() {
            let (Some(start), Some(end)) =
                (parse_tag(line, "black_start"), parse_tag(line, "black_end"))
            else {
                continue;
            };
            let run = BlackRun {
                start_seconds: start,
                end_seconds: end,
            };
            // End-anchored selection: among qualifying runs the one ending
            // nearest the window end wins; ties break toward the longer run.
            let better = best
                .map(|b| {
                    let dist_run = (window_seconds as f64 - run.end_seconds).abs();
                    let dist_best = (window_seconds as f64 - b.end_seconds).abs();
                    let len_run = run.end_seconds - run.start_seconds;
                    let len_best = b.end_seconds - b.start_seconds;
                    dist_run < dist_best || (dist_run == dist_best && len_run > len_best)
                })
                .unwrap_or(true);
            if better {
                best = Some(run);
            }
        }
        // Phase 2 — start refinement on the true 1 s grid, strict threshold.
        if let Some(run) = best.as_mut() {
            if run.start_seconds > 0.0 {
                let probe_start = (run.start_seconds - START_REFINE_BACK).max(0.0);
                let probe_len = (run.start_seconds - probe_start + 1.0).min(window_seconds as f64);
                let probe = tokio::process::Command::new("ffmpeg")
                    .args([
                        "-v",
                        "info",
                        "-ss",
                        &(offset + probe_start).to_string(),
                        "-t",
                        &probe_len.to_string(),
                        "-i",
                    ])
                    .arg(path)
                    .arg("-an")
                    .args([
                        "-vf",
                        &format!("fps=1,blackdetect=d=0.1:pic_th={refine_pic_th}:pix_th={pix_th}"),
                        "-f",
                        "null",
                        "-",
                    ])
                    .output()
                    .await
                    .map_err(|e| spawn_error("ffmpeg spawn failed", e))?;
                if probe.status.success() {
                    let stderr = String::from_utf8_lossy(&probe.stderr);
                    let segments: Vec<(f64, f64)> = stderr
                        .lines()
                        .filter_map(|line| {
                            let s = parse_tag(line, "black_start")?;
                            let e = parse_tag(line, "black_end")?;
                            Some((probe_start + s, probe_start + e))
                        })
                        .collect();
                    let refined = refine_run_start(
                        &segments,
                        run.start_seconds,
                        START_REFINE_BACK,
                        START_REFINE_GAP,
                    );
                    if refined < run.start_seconds {
                        run.start_seconds = refined;
                    }
                }
            }
        }
        Ok(best)
    }

    /// Start time of the last quiet stretch ≥ 2 s in the window (a boundary
    /// hint only, never a marker by itself).
    pub async fn detect_silence(
        &self,
        path: &Path,
        offset: f64,
        window_seconds: u32,
        audio_track: Option<i64>,
    ) -> Result<Option<f64>, MarkerExtractError> {
        let map = audio_track
            .map(|index| format!("0:{index}"))
            .unwrap_or_else(|| "0:a:0".to_owned());
        let output = tokio::process::Command::new("ffmpeg")
            .args([
                "-v",
                "info",
                "-ss",
                &offset.to_string(),
                "-t",
                &window_seconds.to_string(),
                "-i",
            ])
            .arg(path)
            .args([
                "-map",
                &map,
                "-af",
                "silencedetect=noise=-30dB:d=2",
                "-f",
                "null",
                "-",
            ])
            .output()
            .await
            .map_err(|e| spawn_error("ffmpeg spawn failed", e))?;
        if !output.status.success() {
            return Err(MarkerExtractError::SilencedetectFailed(
                String::from_utf8_lossy(&output.stderr).into_owned(),
            ));
        }
        let stderr = String::from_utf8_lossy(&output.stderr);
        Ok(stderr
            .lines()
            .filter_map(|l| parse_tag(l, "silence_start"))
            .next_back())
    }
}

/// Map a subprocess spawn error: a missing binary is its own variant.
fn spawn_error(context: &str, e: std::io::Error) -> MarkerExtractError {
    if e.kind() == std::io::ErrorKind::NotFound {
        MarkerExtractError::FfmpegNotFound
    } else {
        MarkerExtractError::ExtractionFailed(format!("{context}: {e}"))
    }
}

/// Extract a `key:<float>` tag from an ffmpeg filter log line.
fn parse_tag(line: &str, key: &str) -> Option<f64> {
    let needle = format!("{key}:");
    let pos = line.find(&needle)?;
    line[pos + needle.len()..]
        .split(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-' || c == 'e' || c == '+'))
        .next()
        .and_then(|s| s.parse::<f64>().ok())
}
