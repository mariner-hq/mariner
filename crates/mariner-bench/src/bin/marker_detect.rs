//! MAR-045 phase 2A validation tool: run the prototype detector against a
//! real season of episode files and print the detected intro/credits
//! intervals for a human eyeball pass.
//!
//! This is NOT a server binary — it exercises the exact pipeline the worker
//! pool runs (`analyze_season`): ffmpeg window extraction → per-second
//! fingerprint → `SimilarityDetector` consensus. It exists so the algorithm
//! can be validated against a real corpus (plan B.2A) before 2B
//! productionization. It lives in `mariner-bench` with the other dev
//! tooling (ADR-001 amendment) — never part of the shipped server binary.
//!
//! Usage:
//! ```text
//! cargo run --release -p mariner-bench --bin marker_detect \
//!     "/home/user/Mariner/tv/Example Title (2014)/Season 01"
//! ```
//!
//! Optional trailing args: `[consensus_ratio] [min_episodes]` (defaults 0.6, 3).
//! Windows use the same defaults as the server config (`[markers]`).
//!
//! Diagnostic mode: `marker_detect --pair <file1> <file2> [window_seconds]`
//! fingerprints the two files' openings and prints the per-offset match
//! profile (exact + Hamming-tolerant), to see *why* consensus fails on real
//! audio before tuning the detector.
//!
//! `marker_detect --energy <file1> <file2> [window_seconds]` cross-correlates
//! the per-second loudness envelopes — an encoding-robust check for whether a
//! shared intro exists at all.

use mariner_core::services::markers::{
    fuse_credits, window_pair, CreditsMethod, DetectionOutcome, EpisodeSignals,
    FfmpegMarkerAnalysisRunner, Interval, IntroCreditsDetector, MarkerAnalysisRunner,
    RejectionReason, SimilarityDetector,
};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::time::Instant;

const INTRO_CAP_SECONDS: u32 = 600;
const CREDITS_CAP_SECONDS: u32 = 300;
const WINDOW_FRACTION: f64 = 0.5;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(|s| s.as_str()) == Some("--pair") {
        return pair_probe(&args[1..]).await;
    }
    if args.first().map(|s| s.as_str()) == Some("--energy") {
        return energy_probe(&args[1..]).await;
    }
    if args.first().map(|s| s.as_str()) == Some("--lab") {
        return lab_probe(&args[1..]).await;
    }
    if args.first().map(|s| s.as_str()) == Some("--offsets") {
        return offsets_probe(&args[1..]).await;
    }
    if args.first().map(|s| s.as_str()) == Some("--credits-scan") {
        return credits_scan(&args[1..]).await;
    }
    if args.first().map(|s| s.as_str()) == Some("--eval") {
        return eval_mode(&args[1..]).await;
    }
    if args.is_empty() {
        eprintln!(
            "usage: marker_detect <season-dir> [consensus_ratio] [min_episodes] [match_tolerance] [min_season_coverage] [min_run_len]\n\
             e.g. marker_detect '/home/user/Mariner/tv/Example Title (2014)/Season 01'\n\
             defaults: consensus_ratio=0.5 min_episodes=3 match_tolerance=12 min_season_coverage=0.5 min_run_len=15 (production config)\n\
             corpus scoring: marker_detect --eval ground-truth.json [min_run_len]  (writes eval-report.json)\n\
             A/B the intro floor: marker_detect --eval ground-truth.json 20  (back to the pre-adoption 20 s)"
        );
        std::process::exit(2);
    }
    let dir = PathBuf::from(&args[0]);
    let params = ScanParams {
        consensus_ratio: args.get(1).map(|s| s.parse().unwrap_or(0.5)).unwrap_or(0.5),
        min_episodes: args.get(2).map(|s| s.parse().unwrap_or(3)).unwrap_or(3),
        match_tolerance: args.get(3).map(|s| s.parse().unwrap_or(12)).unwrap_or(12),
        min_season_coverage: args.get(4).map(|s| s.parse().unwrap_or(0.5)).unwrap_or(0.5),
        min_run_len: args.get(5).map(|s| s.parse().unwrap_or(15)).unwrap_or(15),
    };

    let scan = scan_season(&dir, params).await?;
    println!(
        "season: {}\nfiles: {} | consensus_ratio={} | min_episodes={} | match_tolerance={} | min_season_coverage={} | min_run_len={} | intro_cap={INTRO_CAP_SECONDS}s | credits_cap={CREDITS_CAP_SECONDS}s | fraction={WINDOW_FRACTION}\n",
        dir.display(),
        scan.files.len(),
        params.consensus_ratio,
        params.min_episodes,
        params.match_tolerance,
        params.min_season_coverage,
        params.min_run_len,
    );
    println!(
        "extraction+fingerprint: {:.1}s ({:.1}s/file avg)\n",
        scan.extraction_elapsed,
        scan.extraction_elapsed / scan.signals.len().max(1) as f64
    );

    if scan.signals.len() < params.min_episodes {
        eprintln!(
            "{} of {} files produced signals — below min_episodes={}; nothing to detect.",
            scan.signals.len(),
            scan.files.len(),
            params.min_episodes
        );
        std::process::exit(1);
    }

    print_season_scan(&scan, params);
    Ok(())
}

const MIN_EPISODE_DURATION: f64 = 60.0;
/// Structural pass defaults — mirrored from the server config (`[markers]`,
/// ADR-015 four-place sync).
const STRUCT_MIN_RUN: f64 = 25.0;
const STRUCT_END_ANCHOR: f64 = 120.0;
const STRUCT_SCAN_FPS: f64 = 1.0;
/// Phase-1 blackdetect existence gate — corpus-validated at 0.90 (2026-09-02;
/// 0.80 measured and reverted: admits Example Title dark scenes, still misses
/// real Example Title). Mirrors the server config (`[markers]`).
const STRUCT_PIC_TH: f64 = 0.90;
/// The STRICT threshold for the start-refinement probe — stays at the
/// pre-two-tier value; the chain is where dark-scene FPs chained in.
const STRUCT_REFINE_PIC_TH: f64 = 0.90;
const STRUCT_PIX_TH: f64 = 0.10;
/// Eval edge tolerances: ±5 s is the player's eligibility window
/// (`[start−5, end]` intro / `[start−30, end]` credits) — the UX a user
/// actually feels; ±10 s is the looser corpus eyeball tolerance. The scorer
/// reports BOTH (architect, 2026-09-01) so a clean-looking corpus can't hide
/// a pill that lands noticeably early or late.
const EVAL_TOLERANCES: [f64; 2] = [5.0, 10.0];

/// The scan parameters the lab runs with — defaults mirror the server's
/// `[markers]` config (ADR-015 four-place sync).
#[derive(Clone, Copy)]
struct ScanParams {
    consensus_ratio: f64,
    min_episodes: usize,
    match_tolerance: u32,
    min_season_coverage: f64,
    /// The agreeing-run floor for audio consensus — the corpus A/B knob.
    /// Production default 15 (corpus-adopted 2026-09-02 for BB's 16–17 s
    /// title cards; FP-guard shows clean). Mirrors the detector's
    /// `min_run_len`.
    min_run_len: usize,
}

impl Default for ScanParams {
    fn default() -> Self {
        ScanParams {
            consensus_ratio: 0.5,
            min_episodes: 3,
            match_tolerance: 12,
            min_season_coverage: 0.5,
            min_run_len: 15,
        }
    }
}

/// One episode's scan outcome — every file that passed the duration gate gets
/// one, whether it produced signals or was skipped (the reason recorded for
/// the corpus pass).
struct ScanEpisode {
    label: String,
    duration: f64,
    path: PathBuf,
    audio_track_index: Option<i64>,
    audio_track_language: Option<String>,
    skip: Option<RejectionReason>,
    extraction_seconds: f64,
    /// The episode's index in `SeasonScan.signals`/`paths`/`labels` — `None`
    /// when it was skipped (below floor / extraction failure) and thus has no
    /// signal row. Signal-indexed data (outcome, fused credits, structural)
    /// must be read through this, never through the episode index: a skipped
    /// episode in the middle of a season shifts the two index spaces apart.
    signal_index: Option<usize>,
}

/// The structural black-run result for one episode: the accepted (end-anchored)
/// run in content time, the raw pre-anchor run (diagnostics), and the reason
/// no run qualified.
struct StructuralScan {
    accepted: Option<(f64, f64)>,
    raw: Option<(f64, f64)>,
    rejection: Option<RejectionReason>,
}

/// The full per-season scan — the production `analyze_season` pipeline,
/// mirrored exactly: windows → fingerprint → `SimilarityDetector` consensus →
/// structural black-run pass → fusion. Shared by the human `main` table and
/// the `--eval` corpus scorer so the lab always measures what production runs.
struct SeasonScan {
    files: Vec<PathBuf>,
    /// The FULL episode list (every file that passed the duration gate,
    /// skipped or not) — the eval matches ground truth against this.
    episodes: Vec<ScanEpisode>,
    /// Parallel to `signals` — the file record for each analyzed episode.
    labels: Vec<(String, f64)>,
    signals: Vec<EpisodeSignals>,
    /// `None` when below the episode floor (audio consensus skipped; the
    /// structural pass still runs — D-12).
    outcome: Option<DetectionOutcome>,
    /// Per-signal structural results.
    structural: Vec<StructuralScan>,
    /// Per-signal fused credits (content time + provenance method).
    fused_credits: Vec<Option<(f64, f64, CreditsMethod)>>,
    structural_or_fused: usize,
    extraction_elapsed: f64,
    detect_elapsed: f64,
}

/// The production pipeline, end to end — the lab's mirror of
/// `MarkerAnalysisService::analyze_season`.
async fn scan_season(
    dir: &Path,
    params: ScanParams,
) -> Result<SeasonScan, Box<dyn std::error::Error>> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .map(|e| {
                    matches!(
                        e.to_ascii_lowercase().as_str(),
                        "mp4" | "mkv" | "webm" | "m4v"
                    )
                })
                .unwrap_or(false)
        })
        .collect();
    files.sort_by_key(|p| episode_rank(p));

    let runner = FfmpegMarkerAnalysisRunner;
    let mut episodes: Vec<ScanEpisode> = Vec::new();
    let mut signals: Vec<EpisodeSignals> = Vec::new();
    // Parallel to `signals` — labels + paths (the original `main` shape).
    let mut labels: Vec<(String, f64)> = Vec::new();
    let mut paths: Vec<PathBuf> = Vec::new();
    let extraction_started = Instant::now();

    for path in &files {
        let ep_started = Instant::now();
        let (duration, track_index, track_language) = probe_basics(path).await?;
        let mut ep = ScanEpisode {
            label: path.file_name().unwrap().to_string_lossy().into_owned(),
            duration,
            path: path.clone(),
            audio_track_index: track_index,
            audio_track_language: track_language,
            skip: None,
            extraction_seconds: 0.0,
            signal_index: None,
        };
        if duration < MIN_EPISODE_DURATION {
            eprintln!(
                "skip {}: duration {duration:.0}s < {MIN_EPISODE_DURATION:.0}s",
                ep.label
            );
            ep.skip = Some(RejectionReason::TooShort);
            ep.extraction_seconds = ep_started.elapsed().as_secs_f64();
            episodes.push(ep);
            continue;
        }
        // Computed as a pair — independent floors overlap on short episodes
        // (same code path as the worker, B.9.5 follow-up).
        let (intro_window, credits_window) = window_pair(
            duration,
            INTRO_CAP_SECONDS,
            WINDOW_FRACTION,
            CREDITS_CAP_SECONDS,
            WINDOW_FRACTION,
        );

        // Per-episode extraction failures degrade to non-voting (D-7) — the
        // same policy the worker uses.
        let opening = match runner
            .extract_window(path, 0.0, intro_window, track_index)
            .await
        {
            Ok(pcm) => fingerprint(&pcm),
            Err(e) => {
                eprintln!("skip {}: opening extraction failed ({e})", ep.label);
                ep.skip = Some(RejectionReason::ExtractionFailed);
                ep.extraction_seconds = ep_started.elapsed().as_secs_f64();
                episodes.push(ep);
                continue;
            }
        };
        let closing = match runner
            .extract_window(
                path,
                (duration - credits_window as f64).max(0.0),
                credits_window,
                track_index,
            )
            .await
        {
            Ok(pcm) => fingerprint(&pcm),
            Err(e) => {
                eprintln!("skip {}: closing extraction failed ({e})", ep.label);
                ep.skip = Some(RejectionReason::ExtractionFailed);
                ep.extraction_seconds = ep_started.elapsed().as_secs_f64();
                episodes.push(ep);
                continue;
            }
        };
        ep.extraction_seconds = ep_started.elapsed().as_secs_f64();
        // Record the episode's signal index BEFORE pushing — skipped episodes
        // (above) never reach here, so episode index ≠ signal index whenever
        // a season contains a skip.
        ep.signal_index = Some(signals.len());
        signals.push(EpisodeSignals {
            item_id: mariner_core::domain::ItemId::new(),
            duration_seconds: duration,
            opening,
            closing,
            credits_window_len: credits_window,
        });
        labels.push((ep.label.clone(), duration));
        paths.push(path.clone());
        episodes.push(ep);
    }
    let extraction_elapsed = extraction_started.elapsed().as_secs_f64();

    let (outcome, detect_elapsed) = if signals.len() < params.min_episodes {
        (None, 0.0)
    } else {
        let started = Instant::now();
        let outcome = SimilarityDetector::new(
            params.consensus_ratio,
            params.min_episodes,
            params.match_tolerance,
            params.min_season_coverage,
        )
        .with_min_run_len(params.min_run_len)
        .detect(&signals);
        (Some(outcome), started.elapsed().as_secs_f64())
    };

    // Structural credits pass + fusion — production D-11 amendment, mirrored
    // so the lab answers "will production show Skip Credits?" end-to-end:
    // the black-run pass runs for EVERY episode (not just those whose audio
    // found nothing) and the two signals are fused per episode (union when
    // contiguous, else the longer interval). Same defaults as the config.
    // Runs even below the episode floor (D-12).
    let mut structural = Vec::with_capacity(signals.len());
    for (i, signal) in signals.iter().enumerate() {
        let duration = signal.duration_seconds;
        let credits_window = window_pair(
            duration,
            CREDITS_CAP_SECONDS,
            WINDOW_FRACTION,
            CREDITS_CAP_SECONDS,
            WINDOW_FRACTION,
        )
        .1;
        let offset = (duration - credits_window as f64).max(0.0);
        let mut st = StructuralScan {
            accepted: None,
            raw: None,
            rejection: None,
        };
        let run = runner
            .detect_black_run(
                paths[i].as_path(),
                offset,
                credits_window,
                STRUCT_SCAN_FPS,
                STRUCT_MIN_RUN,
                STRUCT_PIC_TH,
                STRUCT_PIX_TH,
                STRUCT_REFINE_PIC_TH,
            )
            .await;
        match run {
            Ok(Some(r)) => {
                let end = offset + r.end_seconds;
                st.raw = Some((offset + r.start_seconds, end));
                // End-anchor gate (B.12.5): a qualifying run ends within 120 s
                // of the file end — narrative fades deep inside the window
                // don't count.
                if duration - end <= STRUCT_END_ANCHOR {
                    st.accepted = Some((offset + r.start_seconds, end));
                } else {
                    st.rejection = Some(RejectionReason::StructuralEndAnchor);
                }
            }
            Ok(None) => st.rejection = Some(RejectionReason::StructuralNoBlackRun),
            Err(e) => {
                eprintln!("note {}: structural scan failed ({e})", labels[i].0);
                st.rejection = Some(RejectionReason::StructuralScanFailed);
            }
        }
        structural.push(st);
    }

    // Fuse audio + structural per episode — the production `fuse_credits`
    // rule, so the display matches what gets persisted.
    let audio_confidence = outcome.as_ref().map(|o| o.confidence).unwrap_or(0.0);
    let mut fused_credits: Vec<Option<(f64, f64, CreditsMethod)>> = vec![None; signals.len()];
    let mut structural_or_fused = 0usize;
    for (i, signal) in signals.iter().enumerate() {
        let audio = outcome
            .as_ref()
            .and_then(|o| o.credits.get(i))
            .and_then(|o| o.as_ref())
            .map(|intv| (*intv, audio_confidence));
        let structural_opt = structural[i].accepted.map(|(s, e)| {
            let window = signal.credits_window_len.max(1) as f64;
            (
                Interval {
                    start_seconds: s,
                    end_seconds: e,
                },
                ((e - s) / window).clamp(0.0, 1.0),
            )
        });
        let decision = fuse_credits(audio, structural_opt);
        if let Some(d) = decision {
            if d.method != CreditsMethod::Audio {
                structural_or_fused += 1;
            }
            fused_credits[i] = Some((d.interval.start_seconds, d.interval.end_seconds, d.method));
        }
    }

    Ok(SeasonScan {
        files,
        episodes,
        labels,
        signals,
        outcome,
        structural,
        fused_credits,
        structural_or_fused,
        extraction_elapsed,
        detect_elapsed,
    })
}

/// The human-readable season table (the pre-refactor `main` output, unchanged).
fn print_season_scan(scan: &SeasonScan, params: ScanParams) {
    let Some(outcome) = scan.outcome.as_ref() else {
        return; // below-floor handled by the caller before printing
    };
    println!(
        "{:<42} {:>7} {:>6} {:>6}  {:<28} {:<28}",
        "file", "dur(s)", "opn", "cls", "intro", "credits"
    );
    println!("{}", "-".repeat(130));
    for (i, signal) in scan.signals.iter().enumerate() {
        let (label, duration) = &scan.labels[i];
        let intro = outcome
            .intros
            .get(i)
            .and_then(|o| o.as_ref())
            .map(fmt_interval)
            .unwrap_or_else(|| "—".into());
        let credits = scan.fused_credits[i]
            .map(|(s, e, method)| {
                let tag = match method {
                    CreditsMethod::Audio => ' ',
                    CreditsMethod::Structural => '*',
                    CreditsMethod::Fused => '+',
                };
                format!("[{s:.0}s → {e:.0}s]{tag}")
            })
            .unwrap_or_else(|| "—".into());
        println!(
            "{:<42} {:>7.0} {:>6} {:>6}  {:<28} {:<28}",
            truncate(label, 42),
            duration,
            signal.opening.len(),
            signal.closing.len(),
            intro,
            credits
        );
    }
    println!("{}", "-".repeat(130));
    println!(
        "confidence: {:.2} (mean consensus votes / (n−1) over detected positions)",
        outcome.confidence
    );
    println!("intro runs: {:?}", outcome.diagnostics.intro_runs);
    println!(
        "credits runs (window-local): {:?}",
        outcome.diagnostics.credits_runs
    );
    println!("intro clusters: {:?}", outcome.diagnostics.intro_clusters);
    println!(
        "credits clusters: {:?}",
        outcome.diagnostics.credits_clusters
    );
    println!(
        "intro coverage: {:.2} | credits coverage: {:.2} (min_season_coverage={})",
        outcome.diagnostics.intro_coverage,
        outcome.diagnostics.credits_coverage,
        params.min_season_coverage
    );
    println!(
        "structural/fused credits: {} episode(s) via the D-11 black-run pass (* structural-only, + audio+structural fused, unmarked = audio-only)",
        scan.structural_or_fused
    );
    println!("consensus votes: {:?}", outcome.diagnostics.votes);
    println!("detect: {:.3}s", scan.detect_elapsed);
}

/// Probe a file's duration and its FIRST audio stream (ffprobe global stream
/// index + language tag) — the same primary-audio definition the player uses
/// (first audio stream by index). `None` tracks are unprobed/no-audio files.
async fn probe_basics(
    path: &Path,
) -> Result<(f64, Option<i64>, Option<String>), Box<dyn std::error::Error>> {
    let out = tokio::process::Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-print_format",
            "json",
            "-show_entries",
            "format=duration:stream=index,codec_type:stream_tags=language",
        ])
        .arg(path)
        .output()
        .await?;
    if !out.status.success() {
        return Err(format!(
            "ffprobe failed for {}: {}",
            path.display(),
            String::from_utf8_lossy(&out.stderr)
        )
        .into());
    }
    let parsed: FfprobeBasics = serde_json::from_slice(&out.stdout)?;
    let duration = parsed
        .format
        .and_then(|f| f.duration)
        .and_then(|d| d.parse::<f64>().ok())
        .ok_or_else(|| format!("no duration in probe of {}", path.display()))?;
    let first_audio = parsed
        .streams
        .into_iter()
        .find(|s| s.codec_type.as_deref() == Some("audio"));
    Ok((
        duration,
        first_audio.as_ref().and_then(|s| s.index),
        first_audio.and_then(|s| s.tags.and_then(|t| t.language)),
    ))
}

#[derive(serde::Deserialize)]
struct FfprobeBasics {
    #[serde(default)]
    streams: Vec<FfprobeStreamBasics>,
    format: Option<FfprobeFormatBasics>,
}

#[derive(serde::Deserialize)]
struct FfprobeStreamBasics {
    index: Option<i64>,
    codec_type: Option<String>,
    tags: Option<FfprobeTags>,
}

#[derive(serde::Deserialize)]
struct FfprobeTags {
    language: Option<String>,
}

#[derive(serde::Deserialize)]
struct FfprobeFormatBasics {
    duration: Option<String>,
}

// ---------------------------------------------------------------------------
// --eval — corpus scoring (B.11 step 1)
// ---------------------------------------------------------------------------

/// Ground-truth JSON: `{"seasons": [{"dir": ..., "episodes": [{"file": ...,
/// "intro": [s, e]?, "credits": [s, e]?, "class": "..."?}]}]}`. Intervals
/// are optional (absent/null = none expected). `class` names a
/// failure-taxonomy bucket when the inferred one (intro at_start/shifted/none,
/// credits present/none) isn't specific enough — e.g. "credits_diff_music".
#[derive(serde::Deserialize)]
struct GroundTruth {
    seasons: Vec<GtSeason>,
}

#[derive(serde::Deserialize)]
struct GtSeason {
    dir: String,
    episodes: Vec<GtEpisode>,
}

#[derive(serde::Deserialize)]
struct GtEpisode {
    file: String,
    #[serde(default)]
    class: Option<String>,
    #[serde(default)]
    intro: Option<(f64, f64)>,
    #[serde(default)]
    credits: Option<(f64, f64)>,
}

/// Per-class/per-kind recall + false-positive counters at ONE tolerance.
/// IoU accumulates over episodes where BOTH intervals exist (tolerance-
/// independent boundary quality — the `[270→286]`-exact vs `[250→286]`-sloppy
/// distinction the ±5/±10 binary hides).
#[derive(Default, Clone, Copy, Serialize)]
struct Score {
    expected: usize,
    tp: usize,
    fns: usize,
    fp: usize,
    iou_sum: f64,
    iou_n: usize,
}

impl Score {
    /// `None` when nothing was expected — recall is undefined, not 0.
    fn recall(&self) -> Option<f64> {
        (self.expected > 0).then(|| self.tp as f64 / self.expected as f64)
    }
    fn precision(&self) -> Option<f64> {
        let det = self.tp + self.fp;
        (det > 0).then(|| self.tp as f64 / det as f64)
    }
    /// Mean IoU over episodes where both intervals exist; `None` when none.
    fn mean_iou(&self) -> Option<f64> {
        (self.iou_n > 0).then(|| self.iou_sum / self.iou_n as f64)
    }
}

/// One episode's full record in the report — the "why no marker" diagnostic
/// surface: ground truth, detection, rejection reason, and the audio track
/// actually analyzed (the track-selection-mismatch check, architect 2026-09-01).
#[derive(Serialize)]
struct EpisodeReport {
    label: String,
    duration_seconds: f64,
    audio_track_index: Option<i64>,
    audio_track_language: Option<String>,
    skip: Option<RejectionReason>,
    intro_gt: Option<(f64, f64)>,
    intro_detected: Option<(f64, f64)>,
    intro_rejection: Option<RejectionReason>,
    credits_gt: Option<(f64, f64)>,
    credits_detected: Option<(f64, f64)>,
    credits_method: Option<CreditsMethod>,
    credits_rejection: Option<RejectionReason>,
    structural_raw: Option<(f64, f64)>,
    structural_rejection: Option<RejectionReason>,
    extraction_seconds: f64,
    /// Signed boundary errors, `detected − gt` in seconds (negative = the
    /// marker starts/ends early). `None` when either interval is missing.
    /// IoU is over the two intervals when both exist. The matrix columns the
    /// FN/FP taxonomy sorts on.
    intro_start_err: Option<f64>,
    intro_end_err: Option<f64>,
    intro_iou: Option<f64>,
    credits_start_err: Option<f64>,
    credits_end_err: Option<f64>,
    credits_iou: Option<f64>,
    intro_match5: bool,
    intro_match10: bool,
    credits_match5: bool,
    credits_match10: bool,
}

#[derive(Serialize)]
struct ClassScore {
    kind: &'static str,
    class: String,
    score5: Score,
    score10: Score,
}

#[derive(Serialize)]
struct SeasonReport {
    dir: String,
    files: usize,
    episodes: Vec<EpisodeReport>,
    classes: Vec<ClassScore>,
    extraction_seconds: f64,
    detect_seconds: f64,
}

#[derive(Serialize)]
struct EvalReport {
    params: ScanParamsReport,
    seasons: Vec<SeasonReport>,
    unmatched_gt: Vec<String>,
}

#[derive(Serialize)]
struct ScanParamsReport {
    consensus_ratio: f64,
    min_episodes: usize,
    match_tolerance: u32,
    min_season_coverage: f64,
    min_run_len: usize,
    intro_cap_seconds: u32,
    credits_cap_seconds: u32,
    window_fraction: f64,
    structural_min_run_seconds: f64,
    structural_end_anchor_seconds: f64,
    structural_scan_fps: f64,
    structural_pic_th: f64,
    structural_refine_pic_th: f64,
    structural_pix_th: f64,
    tolerances: [f64; 2],
}

async fn eval_mode(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let Some(gt_path) = args.first() else {
        eprintln!(
            "usage: marker_detect --eval <ground-truth.json> [min_run_len]\n\
             A/B the intro floor: pass 20 to compare against the adopted 15"
        );
        std::process::exit(2);
    };
    let gt_path = PathBuf::from(gt_path);
    let gt: GroundTruth = serde_json::from_str(&std::fs::read_to_string(&gt_path)?)?;
    let mut params = ScanParams::default();
    if let Some(v) = args.get(1) {
        params.min_run_len = v.parse().unwrap_or(15);
    }

    let mut report = EvalReport {
        params: ScanParamsReport {
            consensus_ratio: params.consensus_ratio,
            min_episodes: params.min_episodes,
            match_tolerance: params.match_tolerance,
            min_season_coverage: params.min_season_coverage,
            min_run_len: params.min_run_len,
            intro_cap_seconds: INTRO_CAP_SECONDS,
            credits_cap_seconds: CREDITS_CAP_SECONDS,
            window_fraction: WINDOW_FRACTION,
            structural_min_run_seconds: STRUCT_MIN_RUN,
            structural_end_anchor_seconds: STRUCT_END_ANCHOR,
            structural_scan_fps: STRUCT_SCAN_FPS,
            structural_pic_th: STRUCT_PIC_TH,
            structural_refine_pic_th: STRUCT_REFINE_PIC_TH,
            structural_pix_th: STRUCT_PIX_TH,
            tolerances: EVAL_TOLERANCES,
        },
        seasons: Vec::new(),
        unmatched_gt: Vec::new(),
    };

    for season in &gt.seasons {
        let dir = PathBuf::from(&season.dir);
        if !dir.is_dir() {
            eprintln!("--eval: season dir not found: {}", dir.display());
            std::process::exit(2);
        }
        let scan = scan_season(&dir, params).await?;
        let season_report = score_season(
            &season.dir,
            &scan,
            &season.episodes,
            &mut report.unmatched_gt,
        );
        println!("\n========== {} ==========", season.dir);
        print_episode_table(&scan, &season_report);
        print_rejections(&season_report);
        print_class_table(&season_report);
        report.seasons.push(season_report);
    }

    print_totals(&report);
    if !report.unmatched_gt.is_empty() {
        eprintln!(
            "\n--eval: {} GT entries matched no scanned file:",
            report.unmatched_gt.len()
        );
        for u in &report.unmatched_gt {
            eprintln!("  {u}");
        }
    }
    let out_path = gt_path.with_file_name("eval-report.json");
    std::fs::write(&out_path, serde_json::to_string_pretty(&report)?)?;
    println!("\nreport written to {}", out_path.display());
    Ok(())
}

/// Score one season against its ground-truth entries and build the report
/// record (episodes + per-class counters at both tolerances).
fn score_season(
    dir: &str,
    scan: &SeasonScan,
    gt_episodes: &[GtEpisode],
    unmatched: &mut Vec<String>,
) -> SeasonReport {
    // Match GT entries to scanned episodes by exact file name, then by the
    // episode NUMBER alone (S01E01-style) — GT naming may differ from the
    // actual files ("Example Title S01E01.mkv" vs "11.22.63.S01E01.mp4"). The
    // number fallback only fires when exactly one scanned file has that
    // number (a non-unique number means the name really is ambiguous).
    let mut by_name: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    let mut by_number: std::collections::HashMap<u64, Vec<usize>> =
        std::collections::HashMap::new();
    for (i, ep) in scan.episodes.iter().enumerate() {
        by_name.insert(ep.label.as_str(), i);
        if let Some(n) = episode_number(&ep.path) {
            by_number.entry(n).or_default().push(i);
        }
    }
    let mut gt_by_scan: Vec<Option<&GtEpisode>> = vec![None; scan.episodes.len()];
    for gt in gt_episodes {
        let gname = Path::new(&gt.file)
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let idx = by_name.get(gname.as_str()).copied().or_else(|| {
            let n = episode_number(Path::new(&gt.file))?;
            match by_number.get(&n) {
                Some(v) if v.len() == 1 => Some(v[0]),
                _ => None,
            }
        });
        match idx {
            Some(i) => gt_by_scan[i] = Some(gt),
            None => unmatched.push(format!("{dir}: {}", gt.file)),
        }
    }

    let mut episodes: Vec<EpisodeReport> = Vec::with_capacity(scan.episodes.len());
    let mut class_scores: std::collections::BTreeMap<(&'static str, String), (Score, Score)> =
        std::collections::BTreeMap::new();

    for (i, ep) in scan.episodes.iter().enumerate() {
        let gt = gt_by_scan[i];
        let intro_gt = gt.and_then(|g| g.intro);
        let credits_gt = gt.and_then(|g| g.credits);
        // Signal-indexed data goes through the episode's signal index — a
        // skipped episode (TooShort / extraction failure) shifts episode
        // indices away from signal indices, so `i` must never index
        // signals/fused/structural directly.
        let sig = ep.signal_index;
        let intro_detected = sig
            .and_then(|s| scan.outcome.as_ref().and_then(|o| o.intros.get(s)))
            .and_then(|o| o.as_ref())
            .map(|iv| (iv.start_seconds, iv.end_seconds));
        let intro_rejection = sig
            .and_then(|s| {
                scan.outcome
                    .as_ref()
                    .and_then(|o| o.diagnostics.intro_rejections.get(s))
            })
            .copied()
            .flatten()
            .or(ep.skip)
            .or_else(|| {
                scan.outcome
                    .is_none()
                    .then_some(RejectionReason::BelowSeasonFloor)
            });
        let credits_detected = sig
            .and_then(|s| scan.fused_credits.get(s))
            .and_then(|f| *f)
            .map(|(s2, e, _)| (s2, e));
        let credits_method = sig
            .and_then(|s| scan.fused_credits.get(s))
            .and_then(|f| *f)
            .map(|(_, _, m)| m);
        let structural_rejection = sig
            .and_then(|s| scan.structural.get(s))
            .and_then(|st| st.rejection);
        let structural_raw = sig
            .and_then(|s| scan.structural.get(s))
            .and_then(|st| st.raw);
        let credits_rejection = if credits_detected.is_some() {
            None
        } else {
            ep.skip
                .or_else(|| {
                    scan.outcome
                        .is_none()
                        .then_some(RejectionReason::BelowSeasonFloor)
                })
                .or_else(|| {
                    sig.and_then(|s| {
                        scan.outcome
                            .as_ref()
                            .and_then(|o| o.diagnostics.credits_rejections.get(s))
                    })
                    .copied()
                    .flatten()
                    .or(structural_rejection)
                })
        };

        let intro_match5 = interval_match(intro_gt, intro_detected, 5.0);
        let intro_match10 = interval_match(intro_gt, intro_detected, 10.0);
        let credits_match5 = interval_match(credits_gt, credits_detected, 5.0);
        let credits_match10 = interval_match(credits_gt, credits_detected, 10.0);
        let (intro_start_err, intro_end_err, intro_iou) =
            interval_metrics(intro_gt, intro_detected);
        let (credits_start_err, credits_end_err, credits_iou) =
            interval_metrics(credits_gt, credits_detected);

        episodes.push(EpisodeReport {
            label: ep.label.clone(),
            duration_seconds: ep.duration,
            audio_track_index: ep.audio_track_index,
            audio_track_language: ep.audio_track_language.clone(),
            skip: ep.skip,
            intro_gt,
            intro_detected,
            intro_rejection,
            credits_gt,
            credits_detected,
            credits_method,
            credits_rejection,
            structural_raw,
            structural_rejection,
            extraction_seconds: ep.extraction_seconds,
            intro_start_err,
            intro_end_err,
            intro_iou,
            credits_start_err,
            credits_end_err,
            credits_iou,
            intro_match5,
            intro_match10,
            credits_match5,
            credits_match10,
        });

        // Only GT-listed episodes contribute to class buckets.
        let Some(gt) = gt else { continue };
        let intro_class = gt
            .class
            .clone()
            .unwrap_or_else(|| infer_intro_class(intro_gt));
        let entry = class_scores.entry(("intro", intro_class)).or_default();
        update_score(&mut entry.0, intro_gt, intro_detected, 5.0);
        update_score(&mut entry.1, intro_gt, intro_detected, 10.0);
        let credits_class = gt
            .class
            .clone()
            .unwrap_or_else(|| infer_credits_class(credits_gt));
        let entry = class_scores.entry(("credits", credits_class)).or_default();
        update_score(&mut entry.0, credits_gt, credits_detected, 5.0);
        update_score(&mut entry.1, credits_gt, credits_detected, 10.0);
    }

    let classes = class_scores
        .into_iter()
        .map(|((kind, class), (score5, score10))| ClassScore {
            kind,
            class,
            score5,
            score10,
        })
        .collect();
    SeasonReport {
        dir: dir.to_owned(),
        files: scan.files.len(),
        episodes,
        classes,
        extraction_seconds: scan.extraction_elapsed,
        detect_seconds: scan.detect_elapsed,
    }
}

/// Both edges within `tol` seconds of the ground truth.
fn interval_match(expected: Option<(f64, f64)>, detected: Option<(f64, f64)>, tol: f64) -> bool {
    match (expected, detected) {
        (Some((es, ee)), Some((ds, de))) => (ds - es).abs() <= tol && (de - ee).abs() <= tol,
        _ => false,
    }
}

/// Intersection-over-union of two intervals; 0 when they don't overlap.
fn interval_iou(gt: (f64, f64), det: (f64, f64)) -> f64 {
    let inter = (gt.1.min(det.1) - gt.0.max(det.0)).max(0.0);
    let union = (gt.1.max(det.1) - gt.0.min(det.0)).max(f64::EPSILON);
    inter / union
}

/// `(start_err, end_err, iou)` — signed edge errors (`detected − gt`, so a
/// negative end error means the marker ends early) plus IoU. All `None` when
/// either interval is missing.
fn interval_metrics(
    expected: Option<(f64, f64)>,
    detected: Option<(f64, f64)>,
) -> (Option<f64>, Option<f64>, Option<f64>) {
    match (expected, detected) {
        (Some(gt), Some(det)) => (
            Some(det.0 - gt.0),
            Some(det.1 - gt.1),
            Some(interval_iou(gt, det)),
        ),
        _ => (None, None, None),
    }
}

/// Signed seconds for the console delta columns ("+2" / "-9"/ "0" / "—").
fn fmt_delta(d: Option<f64>) -> String {
    match d {
        Some(v) => format!("{v:+.0}"),
        None => "—".into(),
    }
}

/// Count one episode's contribution to a class bucket at one tolerance.
/// A missing expected marker counts as a clean pass (`tp`) for the
/// `:none` classes — otherwise the FP-guard class could never show a
/// "correctly nothing" result (Example Title E02's no-outro). The `:none` buckets
/// are excluded from the kind totals (recall/precision there stay about
/// EXPECTED markers only).
fn update_score(
    score: &mut Score,
    expected: Option<(f64, f64)>,
    detected: Option<(f64, f64)>,
    tol: f64,
) {
    score.expected += 1;
    let matched = interval_match(expected, detected, tol);
    if let (Some(gt), Some(det)) = (expected, detected) {
        score.iou_sum += interval_iou(gt, det);
        score.iou_n += 1;
    }
    match (expected, detected) {
        (Some(_), Some(_)) => {
            if matched {
                score.tp += 1;
            } else {
                score.fns += 1;
                score.fp += 1;
            }
        }
        (Some(_), None) => score.fns += 1,
        (None, Some(_)) => score.fp += 1,
        (None, None) => score.tp += 1, // correctly absent
    }
}

fn infer_intro_class(gt: Option<(f64, f64)>) -> String {
    match gt {
        Some((s, _)) if s <= 2.0 => "intro:at_start".to_owned(),
        Some(_) => "intro:shifted".to_owned(),
        None => "intro:none".to_owned(),
    }
}

fn infer_credits_class(gt: Option<(f64, f64)>) -> String {
    if gt.is_some() {
        "credits:present".to_owned()
    } else {
        "credits:none".to_owned()
    }
}

fn fmt_iv(iv: Option<(f64, f64)>) -> String {
    match iv {
        Some((s, e)) => format!("[{s:.0}→{e:.0}]"),
        None => "—".into(),
    }
}

fn fmt_score_row(sc: &Score) -> String {
    format!(
        "{:>4} {:>4} {:>4} {:>4}  {:>6} {:>6}",
        sc.expected,
        sc.tp,
        sc.fns,
        sc.fp,
        sc.recall()
            .map(|r| format!("{r:.2}"))
            .unwrap_or_else(|| "—".into()),
        sc.precision()
            .map(|p| format!("{p:.2}"))
            .unwrap_or_else(|| "—".into()),
    )
}

fn print_episode_table(scan: &SeasonScan, report: &SeasonReport) {
    if scan.outcome.is_none() {
        println!(
            "below episode floor ({} signals < min_episodes) — audio consensus skipped; structural credits still scored",
            scan.signals.len()
        );
    }
    println!(
        "{:<36} {:>7} {:>10} {:>10} {:>4} {:>4}  {:>10} {:>10} {:>3} {:>4} {:>4}",
        "file",
        "dur(s)",
        "intro GT",
        "intro det",
        "Δs",
        "Δe",
        "credits GT",
        "credits det",
        "met",
        "Δs",
        "Δe"
    );
    println!("{}", "-".repeat(116));
    for ep in &report.episodes {
        let met = match ep.credits_method {
            Some(CreditsMethod::Audio) => "aud",
            Some(CreditsMethod::Structural) => "str",
            Some(CreditsMethod::Fused) => "fus",
            None => "—",
        };
        println!(
            "{:<36} {:>7.0} {:>10} {:>10} {:>4} {:>4}  {:>10} {:>10} {:>3} {:>4} {:>4}",
            truncate(&ep.label, 36),
            ep.duration_seconds,
            fmt_iv(ep.intro_gt),
            fmt_iv(ep.intro_detected),
            fmt_delta(ep.intro_start_err),
            fmt_delta(ep.intro_end_err),
            fmt_iv(ep.credits_gt),
            fmt_iv(ep.credits_detected),
            met,
            fmt_delta(ep.credits_start_err),
            fmt_delta(ep.credits_end_err),
        );
    }
    println!("{}", "-".repeat(116));
    println!(
        "Δs/Δe = signed edge error in seconds (detected − GT; −ve = ends early); the ±5s/±10s verdicts live in the class table + eval-report.json"
    );
}

/// Compact "why no marker" lines — the corpus's five-second diagnosis: every
/// episode missing a marker shows the gate that killed it (audio consensus
/// reason / structural reason), so Example Title-class misses are visible without
/// opening eval-report.json.
fn print_rejections(report: &SeasonReport) {
    let rows: Vec<&EpisodeReport> = report
        .episodes
        .iter()
        .filter(|e| e.intro_detected.is_none() || e.credits_detected.is_none())
        .collect();
    if rows.is_empty() {
        return;
    }
    println!("rejections (intro / credits / structural):");
    for ep in &rows {
        let intro = ep
            .intro_rejection
            .map(rejection_tag)
            .unwrap_or_else(|| "✓".into());
        let credits = ep
            .credits_rejection
            .map(rejection_tag)
            .unwrap_or_else(|| "✓".into());
        let structural = ep
            .structural_rejection
            .map(rejection_tag)
            .unwrap_or_else(|| "—".into());
        println!(
            "  {:<40} intro:{:<16} credits:{:<16} structural:{}",
            truncate(&ep.label, 40),
            intro,
            credits,
            structural
        );
    }
}

/// Short stable tags for the console (the JSON carries the full enum).
fn rejection_tag(r: RejectionReason) -> String {
    match r {
        RejectionReason::BelowSeasonFloor => "below_floor".into(),
        RejectionReason::GroupBelowFloor => "group_below_floor".into(),
        RejectionReason::RunTooShort => "too_short".into(),
        RejectionReason::TrivialRun => "trivial".into(),
        RejectionReason::NoSharedSegment => "no_shared".into(),
        RejectionReason::NoRunInGroup => "no_run".into(),
        RejectionReason::SeasonCoverage => "coverage".into(),
        RejectionReason::NoProbe => "no_probe".into(),
        RejectionReason::TooShort => "too_short".into(),
        RejectionReason::ExtractionFailed => "extraction_failed".into(),
        RejectionReason::StructuralNoBlackRun => "no_black_run".into(),
        RejectionReason::StructuralEndAnchor => "end_anchor".into(),
        RejectionReason::StructuralScanFailed => "scan_failed".into(),
    }
}

fn print_class_table(report: &SeasonReport) {
    println!(
        "per-class recall/FP — tol ±5s and ±10s (exp tp fn fp recall prec | tp fn fp recall prec) + IoU (mean over both-present):"
    );
    for c in &report.classes {
        let iou = c
            .score5
            .mean_iou()
            .map(|m| format!("{m:.2} (n={})", c.score5.iou_n))
            .unwrap_or_else(|| "—".into());
        println!(
            "{:<8} {:<22} {} | {}  IoU:{}",
            c.kind,
            c.class,
            fmt_score_row(&c.score5),
            fmt_score_row(&c.score10),
            iou,
        );
    }
}

fn print_totals(report: &EvalReport) {
    // Aggregate every class bucket across seasons, per kind and tolerance.
    let mut intro = (Score::default(), Score::default());
    let mut credits = (Score::default(), Score::default());
    for season in &report.seasons {
        for c in &season.classes {
            // The `:none` classes measure the FP-guard (correct absence); the
            // kind totals stay about EXPECTED markers, so they're excluded.
            if c.class.ends_with(":none") {
                continue;
            }
            let bucket = match c.kind {
                "intro" => &mut intro,
                _ => &mut credits,
            };
            bucket.0.expected += c.score5.expected;
            bucket.0.tp += c.score5.tp;
            bucket.0.fns += c.score5.fns;
            bucket.0.fp += c.score5.fp;
            bucket.1.expected += c.score10.expected;
            bucket.1.tp += c.score10.tp;
            bucket.1.fns += c.score10.fns;
            bucket.1.fp += c.score10.fp;
        }
    }
    println!();
    println!(
        "===== totals across {} season(s) =====",
        report.seasons.len()
    );
    println!("kind     tol   exp  tp  fn  fp  recall  prec");
    for (kind, (s5, s10)) in [("intro", intro), ("credits", credits)] {
        for (label, sc) in [("±5s", s5), ("±10s", s10)] {
            println!(
                "{:<8} {:<5} {:>4} {:>4} {:>4} {:>4}  {:>6} {:>6}",
                kind,
                label,
                sc.expected,
                sc.tp,
                sc.fns,
                sc.fp,
                sc.recall()
                    .map(|r| format!("{r:.2}"))
                    .unwrap_or_else(|| "—".into()),
                sc.precision()
                    .map(|p| format!("{p:.2}"))
                    .unwrap_or_else(|| "—".into()),
            );
        }
    }
    let ext: f64 = report.seasons.iter().map(|s| s.extraction_seconds).sum();
    let det: f64 = report.seasons.iter().map(|s| s.detect_seconds).sum();
    println!("\nextraction+fingerprint total: {ext:.1}s | detect total: {det:.3}s");
}

/// The production fingerprint (current 47-bit prototype, D-9).
fn fingerprint(pcm: &[u8]) -> Vec<u64> {
    mariner_core::services::markers::fingerprint_pcm(pcm)
}

/// `--lab` mode (class-1 intro fix investigation, D-9): extract two windows,
/// compute per-frame log band energies, then profile several prototype hash
/// variants (current 47-bit vs spectral-only vs slope-both vs slope+delta)
/// against each other — per-variant agreement at several tolerances AND a
/// bit-flip profile split by half (spectral vs temporal) for the current
/// hash, to locate WHERE the Example Title-class fragility lives.
#[allow(clippy::needless_range_loop)] // indexes TWO arrays by a shifted offset
async fn lab_probe(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    if args.len() < 4 {
        eprintln!(
            "usage: marker_detect --lab <file_a> <offset_a> <file_b> <offset_b> [window] [search_range]"
        );
        std::process::exit(2);
    }
    let a = PathBuf::from(&args[0]);
    let offset_a: f64 = args[1].parse().unwrap_or(0.0);
    let b = PathBuf::from(&args[2]);
    let offset_b: f64 = args[3].parse().unwrap_or(0.0);
    let window: u32 = args.get(4).map(|s| s.parse().unwrap_or(120)).unwrap_or(120);
    let search_range: i64 = args.get(5).map(|s| s.parse().unwrap_or(30)).unwrap_or(30);

    let runner = FfmpegMarkerAnalysisRunner;
    let ea = energies(&runner.extract_window(&a, offset_a, window, None).await?);
    let eb = energies(&runner.extract_window(&b, offset_b, window, None).await?);
    println!(
        "lab: {}s vs {}s (window {window}s @ +{offset_a}s / +{offset_b}s)\n  {}\n  {}\n",
        ea.len(),
        eb.len(),
        a.display(),
        b.display()
    );

    let variants: Vec<(&str, Vec<u128>, Vec<u128>)> = vec![
        (
            "v0 current 47 (slope-back + temporal-1)",
            hash_slope_back(&ea),
            hash_slope_back(&eb),
        ),
        (
            "v1 spectral-only 23 (slope-back)",
            hash_slope_back_only(&ea),
            hash_slope_back_only(&eb),
        ),
        (
            "v2 slope-both 46 (back+forward)",
            hash_slope_both(&ea),
            hash_slope_both(&eb),
        ),
        (
            "v3 slope-both+temporal 70",
            hash_slope_both_temporal(&ea),
            hash_slope_both_temporal(&eb),
        ),
        (
            "v4 second-order 22 (curvature)",
            hash_second_order(&ea),
            hash_second_order(&eb),
        ),
        (
            "v5 slope-back+curvature 45",
            hash_slope_curvature(&ea),
            hash_slope_curvature(&eb),
        ),
    ];

    println!(
        "{:<32} {:>4} {:>5} {:>7} {:>7} {:>7} {:>7} {:>7}  {:<24}",
        "variant", "bits", "best_d", "tol2", "tol4", "tol8", "tol12", "tol16", "longest run @tol8"
    );
    println!("{}", "-".repeat(110));
    for (name, ha, hb) in &variants {
        let n = ha.len().min(hb.len());
        let bits = (ha
            .first()
            .map(|h| 128 - h.leading_zeros())
            .unwrap_or(0)
            .max(hb.first().map(|h| 128 - h.leading_zeros()).unwrap_or(0)))
            as usize;
        let (best_d, _best_matches) = lab_best_offset(ha, hb, 8, search_range);
        let mut counts = [0usize; 5];
        for t in 0..n {
            let jt = t as i64 + best_d;
            if jt < 0 || jt >= n as i64 {
                continue;
            }
            let d = hamming128(ha[t], hb[jt as usize]);
            for (k, tol) in [2usize, 4, 8, 12, 16].iter().enumerate() {
                if d <= *tol as u32 {
                    counts[k] += 1;
                }
            }
        }
        let run = lab_longest_run(ha, hb, best_d, 8);
        println!(
            "{:<32} {:>4} {:>5} {:>7} {:>7} {:>7} {:>7} {:>7}  [{},{}] ({}s)",
            name,
            bits,
            best_d,
            counts[0],
            counts[1],
            counts[2],
            counts[3],
            counts[4],
            run.0,
            run.1,
            run.1.saturating_sub(run.0).max(1)
        );
    }

    // Bit-flip profile for the CURRENT hash, split spectral vs temporal half.
    let (ha, hb) = (hash_slope_back(&ea), hash_slope_back(&eb));
    let n = ha.len().min(hb.len());
    let (best_d, _) = lab_best_offset(&ha, &hb, 8, search_range);
    let (mut s_flips, mut t_flips) = (Vec::new(), Vec::new());
    for t in 0..n {
        let jt = t as i64 + best_d;
        if jt < 0 || jt >= n as i64 {
            continue;
        }
        let x = ha[t] ^ hb[jt as usize];
        s_flips.push((x & ((1u128 << 23) - 1)).count_ones());
        t_flips.push((x >> 23).count_ones());
    }
    let stat = |v: &[u32]| {
        let mean = v.iter().sum::<u32>() as f64 / v.len().max(1) as f64;
        let le = |k: u32| v.iter().filter(|&&x| x <= k).count();
        (mean, le(2), le(4), le(8))
    };
    let (sm, s2, s4, s8) = stat(&s_flips);
    let (tm, t2, t4, t8) = stat(&t_flips);
    println!("\ncurrent-hash bit flips @ d={best_d} (spectral 23 bits / temporal 24 bits):");
    println!(
        "  spectral: mean {sm:.2} | secs ≤2 {s2} ≤4 {s4} ≤8 {s8} of {}",
        s_flips.len()
    );
    println!(
        "  temporal: mean {tm:.2} | secs ≤2 {t2} ≤4 {t4} ≤8 {t8} of {}",
        t_flips.len()
    );
    Ok(())
}

#[allow(clippy::needless_range_loop)] // two arrays, shifted offset
fn lab_best_offset(ha: &[u128], hb: &[u128], tol: u32, range: i64) -> (i64, usize) {
    let n = ha.len().min(hb.len());
    let mut best = 0i64;
    let mut best_matches = 0usize;
    for d in -range..=range {
        let mut matches = 0usize;
        for t in 0..n {
            let jt = t as i64 + d;
            if jt >= 0 && (jt as usize) < n && hamming128(ha[t], hb[jt as usize]) <= tol {
                matches += 1;
            }
        }
        if matches > best_matches {
            best_matches = matches;
            best = d;
        }
    }
    (best, best_matches)
}

#[allow(clippy::needless_range_loop)] // two arrays, shifted offset
fn lab_longest_run(ha: &[u128], hb: &[u128], d: i64, tol: u32) -> (usize, usize) {
    let n = ha.len().min(hb.len());
    let mut run: Option<(usize, usize)> = None;
    let mut best = (0usize, 0usize);
    for t in 0..n {
        let jt = t as i64 + d;
        let close = jt >= 0 && (jt as usize) < n && hamming128(ha[t], hb[jt as usize]) <= tol;
        if close {
            let (_, e) = run.get_or_insert((t, t));
            *e = t;
        } else if let Some((s, e)) = run.take() {
            if e - s + 1 > best.1 - best.0 {
                best = (s, e);
            }
        }
    }
    if let Some((s, e)) = run {
        if e - s + 1 > best.1 - best.0 {
            best = (s, e);
        }
    }
    best
}

/// Current 47-bit hash (reference): slope-back 23 + temporal-1 24.
fn hash_slope_back(frames: &[Vec<f64>]) -> Vec<u128> {
    use mariner_core::services::markers::BAND_COUNT;
    let mut hashes = Vec::new();
    let mut prev: Option<&Vec<f64>> = None;
    for l in frames {
        let mut hash = 0u128;
        for b in 1..BAND_COUNT {
            if l[b] > l[b - 1] {
                hash |= 1 << (b - 1);
            }
        }
        if let Some(p) = prev {
            for b in 0..BAND_COUNT {
                if l[b] > p[b] {
                    hash |= 1 << (BAND_COUNT - 1 + b);
                }
            }
        }
        prev = Some(l);
        hashes.push(hash);
    }
    hashes
}

/// Spectral shape only — is the fragility in the temporal half?
fn hash_slope_back_only(frames: &[Vec<f64>]) -> Vec<u128> {
    use mariner_core::services::markers::BAND_COUNT;
    frames
        .iter()
        .map(|l| {
            let mut hash = 0u128;
            for b in 1..BAND_COUNT {
                if l[b] > l[b - 1] {
                    hash |= 1 << (b - 1);
                }
            }
            hash
        })
        .collect()
}

/// Chromaprint-classic shape: slope both directions (b vs b−1 AND b vs b+1).
fn hash_slope_both(frames: &[Vec<f64>]) -> Vec<u128> {
    use mariner_core::services::markers::BAND_COUNT;
    frames
        .iter()
        .map(|l| {
            let mut hash = 0u128;
            for b in 1..BAND_COUNT {
                if l[b] > l[b - 1] {
                    hash |= 1 << (b - 1);
                }
            }
            for b in 0..BAND_COUNT - 1 {
                if l[b] > l[b + 1] {
                    hash |= 1 << (BAND_COUNT - 1 + b);
                }
            }
            hash
        })
        .collect()
}

/// Slope-both + temporal-1 (the chromaprint 2D difference grid, 70 bits).
fn hash_slope_both_temporal(frames: &[Vec<f64>]) -> Vec<u128> {
    use mariner_core::services::markers::BAND_COUNT;
    let mut hashes = Vec::new();
    let mut prev: Option<&Vec<f64>> = None;
    for l in frames {
        let mut hash = 0u128;
        for b in 1..BAND_COUNT {
            if l[b] > l[b - 1] {
                hash |= 1 << (b - 1);
            }
        }
        for b in 0..BAND_COUNT - 1 {
            if l[b] > l[b + 1] {
                hash |= 1 << (BAND_COUNT - 1 + b);
            }
        }
        if let Some(p) = prev {
            for b in 0..BAND_COUNT {
                if l[b] > p[b] {
                    hash |= 1 << (2 * BAND_COUNT - 2 + b);
                }
            }
        }
        prev = Some(l);
        hashes.push(hash);
    }
    hashes
}

/// Slope-back + curvature — both spectral-robust, 45 bits total (v5: the
/// candidate production hash; the temporal half is the fragile one, B.11).
fn hash_slope_curvature(frames: &[Vec<f64>]) -> Vec<u128> {
    use mariner_core::services::markers::BAND_COUNT;
    frames
        .iter()
        .map(|l| {
            let mut hash = 0u128;
            for b in 1..BAND_COUNT {
                if l[b] > l[b - 1] {
                    hash |= 1 << (b - 1);
                }
            }
            for b in 1..BAND_COUNT - 1 {
                let left = l[b] - l[b - 1];
                let right = l[b + 1] - l[b];
                if left > right {
                    hash |= 1 << (BAND_COUNT - 1 + (b - 1));
                }
            }
            hash
        })
        .collect()
}

/// Second-order: slope of the SLOPE — the sign of (l[b]−l[b−1]) vs
/// (l[b+1]−l[b]) — curvature, invariant to per-band constant offsets.
fn hash_second_order(frames: &[Vec<f64>]) -> Vec<u128> {
    use mariner_core::services::markers::BAND_COUNT;
    frames
        .iter()
        .map(|l| {
            let mut hash = 0u128;
            for b in 1..BAND_COUNT - 1 {
                let left = l[b] - l[b - 1];
                let right = l[b + 1] - l[b];
                if left > right {
                    hash |= 1 << (b - 1);
                }
            }
            hash
        })
        .collect()
}

/// Per-frame log band energies — the shared grid all lab hash variants build
/// on (D-9: the prototype hash is a swappable function of these).
fn energies(pcm: &[u8]) -> Vec<Vec<f64>> {
    mariner_core::services::markers::frame_log_energies(pcm)
}

/// `--offsets` mode (B.11 alignment diagnosis): print the pairwise alignment
/// matrix for a season's opening windows — best offset (longest-run scoring,
/// the production criterion), its longest run and total matches — so
/// misaligned episode pairs are visible instead of hidden inside consensus.
#[allow(clippy::needless_range_loop)] // indexes TWO arrays by a shifted offset
async fn offsets_probe(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let dir = PathBuf::from(&args[0]);
    let tol: u32 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(12);
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .map(|e| {
                    matches!(
                        e.to_ascii_lowercase().as_str(),
                        "mp4" | "mkv" | "webm" | "m4v"
                    )
                })
                .unwrap_or(false)
        })
        .collect();
    files.sort_by_key(|p| episode_rank(p));
    let runner = FfmpegMarkerAnalysisRunner;
    let mut seqs = Vec::new();
    for path in &files {
        let duration = probe_duration(path).await?;
        let (intro_window, _) = window_pair(
            duration,
            INTRO_CAP_SECONDS,
            WINDOW_FRACTION,
            CREDITS_CAP_SECONDS,
            WINDOW_FRACTION,
        );
        seqs.push((
            path.clone(),
            fingerprint(&runner.extract_window(path, 0.0, intro_window, None).await?),
        ));
    }
    println!(
        "offsets (tol={tol}, longest-run scoring): {}\n",
        dir.display()
    );
    println!("{:<22} {:>22} {:>22}", "pair", "best d", "run/total");
    for i in 0..seqs.len() {
        for j in 0..seqs.len() {
            if i == j {
                continue;
            }
            let (ha, hb) = (&seqs[i].1, &seqs[j].1);
            let n = ha.len().min(hb.len());
            let mut best = 0i64;
            let mut best_score = 0u64;
            for d in -(n as i64)..=n as i64 {
                let (mut run, mut best_run, mut total) = (0usize, 0usize, 0usize);
                for t in 0..n {
                    let jt = t as i64 + d;
                    if jt < 0 || jt >= n as i64 {
                        run = 0;
                        continue;
                    }
                    if hamming(ha[t], hb[jt as usize]) <= tol {
                        run += 1;
                        total += 1;
                        if run > best_run {
                            best_run = run;
                        }
                    } else {
                        run = 0;
                    }
                }
                let score = ((best_run as u64) << 32) | (total as u64);
                if score > best_score {
                    best_score = score;
                    best = d;
                }
            }
            let best_run = (best_score >> 32) as usize;
            let best_total = (best_score & 0xFFFF_FFFF) as usize;
            println!(
                "{:<22} {:>22} {:>22}",
                format!(
                    "E{:02}→E{:02}",
                    episode_rank(&seqs[i].0).1,
                    episode_rank(&seqs[j].0).1
                ),
                best,
                format!("{best_run}s/{best_total}")
            );
        }
    }
    Ok(())
}

/// Popcount of the XOR of two hashes (lab variants are u128 — the 70-bit
/// slope+temporal grid exceeds u64).
fn hamming128(a: u128, b: u128) -> u32 {
    (a ^ b).count_ones()
}

/// Popcount of the XOR of two 47-bit hashes — how many fingerprint bits
/// disagree between two seconds of audio.
fn hamming(a: u64, b: u64) -> u32 {
    (a ^ b).count_ones()
}

/// `--pair` mode: fingerprint two files' windows and show whether the
/// shared content exists and how close the hashes get.
/// Optional args: `[window_seconds] [offset_a] [offset_b] [search_range]`.
async fn pair_probe(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    if args.len() < 2 {
        eprintln!(
            "usage: marker_detect --pair <file1> <file2> [window_seconds] [offset_a] [offset_b] [search_range]"
        );
        std::process::exit(2);
    }
    let a = PathBuf::from(&args[0]);
    let b = PathBuf::from(&args[1]);
    let window = args.get(2).map(|s| s.parse().unwrap_or(120)).unwrap_or(120);
    let offset_a = args.get(3).map(|s| s.parse().unwrap_or(0.0)).unwrap_or(0.0);
    let offset_b = args
        .get(4)
        .map(|s| s.parse().unwrap_or(offset_a))
        .unwrap_or(offset_a);
    let search_range: i64 = args.get(5).map(|s| s.parse().unwrap_or(30)).unwrap_or(30);

    let runner = FfmpegMarkerAnalysisRunner;
    println!(
        "fingerprinting {}s windows at +{offset_a}s / +{offset_b}s of:\n  {}\n  {}\n",
        window,
        a.display(),
        b.display()
    );
    let fa = fingerprint(&runner.extract_window(&a, offset_a, window, None).await?);
    let fb = fingerprint(&runner.extract_window(&b, offset_b, window, None).await?);
    println!("hashes: {} vs {}", fa.len(), fb.len());

    // Popcount distribution — degenerate (mostly-zero) hashes would inflate
    // the tolerant-match baseline with quietness, not content.
    let popcount_stats = |v: &[u64]| {
        let counts: Vec<u32> = v.iter().map(|h| h.count_ones()).collect();
        let mean = counts.iter().sum::<u32>() as f64 / v.len().max(1) as f64;
        let max = counts.iter().copied().max().unwrap_or(0);
        let zeros = counts.iter().filter(|&&c| c == 0).count();
        (mean, max, zeros)
    };
    let (ma, maxa, za) = popcount_stats(&fa);
    let (mb, maxb, zb) = popcount_stats(&fb);
    println!(
        "popcount: a mean={ma:.1} max={maxa} zero-hashes={za} | b mean={mb:.1} max={maxb} zero-hashes={zb}"
    );

    // Per-offset exact + tolerant match counts over the overlap.
    let n = fa.len().min(fb.len());
    println!(
        "\n{:>4} {:>10} {:>10} {:>10} {:>10} {:>10}",
        "off", "exact", "h≤2", "h≤4", "h≤8", "h≤16"
    );
    for d in -search_range..=search_range {
        let (mut e0, mut e2, mut e4, mut e8, mut e16) = (0usize, 0usize, 0usize, 0usize, 0usize);
        for (t, &ha) in fa.iter().enumerate().take(n) {
            let jt = t as i64 + d;
            if jt < 0 || jt >= n as i64 {
                continue;
            }
            let h = hamming(ha, fb[jt as usize]);
            if h == 0 {
                e0 += 1;
            }
            if h <= 2 {
                e2 += 1;
            }
            if h <= 4 {
                e4 += 1;
            }
            if h <= 8 {
                e8 += 1;
            }
            if h <= 16 {
                e16 += 1;
            }
        }
        if e0 > 0 || e4 > n / 3 || e16 > n / 3 {
            println!("{d:>4} {e0:>10} {e2:>10} {e4:>10} {e8:>10} {e16:>10}");
        }
    }

    // At the best tolerant offset, find the longest run of close hashes.
    let mut best_d = 0i64;
    let mut best_close = 0usize;
    for d in -search_range..=search_range {
        let close = fa
            .iter()
            .enumerate()
            .take(n)
            .filter(|&(t, &ha)| {
                let jt = t as i64 + d;
                jt >= 0 && (jt as usize) < n && hamming(ha, fb[jt as usize]) <= 8
            })
            .count();
        if close > best_close {
            best_close = close;
            best_d = d;
        }
    }
    let mut run: Option<(usize, usize)> = None;
    let mut best_run = (0usize, 0usize);
    for (t, &ha) in fa.iter().enumerate().take(n) {
        let jt = t as i64 + best_d;
        let close = jt >= 0 && (jt as usize) < n && hamming(ha, fb[jt as usize]) <= 8;
        if close {
            let (_, e) = run.get_or_insert((t, t));
            *e = t;
        } else if let Some((s, e)) = run.take() {
            if e - s + 1 > best_run.1 - best_run.0 {
                best_run = (s, e);
            }
        }
    }
    if let Some((s, e)) = run {
        if e - s + 1 > best_run.1 - best_run.0 {
            best_run = (s, e);
        }
    }
    println!(
        "\nbest tolerant offset d={best_d}: {best_close}/{n} seconds within h≤8;\nlongest h≤8 run at that offset: [{}, {}] ({}s)",
        best_run.0, best_run.1, best_run.1 - best_run.0 + 1
    );
    // All runs ≥ 3 s at the best offset — clusters that a short intro would
    // leave behind even when the longest run is below MIN_RUN_LEN.
    let mut runs: Vec<(usize, usize)> = Vec::new();
    let mut cur: Option<(usize, usize)> = None;
    for (t, &ha) in fa.iter().enumerate().take(n) {
        let jt = t as i64 + best_d;
        let close = jt >= 0 && (jt as usize) < n && hamming(ha, fb[jt as usize]) <= 8;
        if close {
            let (_, e) = cur.get_or_insert((t, t));
            *e = t;
        } else if let Some((s, e)) = cur.take() {
            if e - s + 1 >= 3 {
                runs.push((s, e));
            }
        }
    }
    if let Some((s, e)) = cur {
        if e - s + 1 >= 3 {
            runs.push((s, e));
        }
    }
    if !runs.is_empty() {
        let desc: Vec<String> = runs
            .iter()
            .map(|(s, e)| format!("[{s},{e}]({}s)", e - s + 1))
            .collect();
        println!("h≤8 runs ≥ 3s at d={best_d}: {}", desc.join(" "));
    }
    Ok(())
}

fn fmt_interval(i: &mariner_core::services::markers::Interval) -> String {
    format!("[{:.0}s → {:.0}s]", i.start_seconds, i.end_seconds)
}

fn truncate(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_owned()
    } else {
        format!("{}…", s.chars().take(n - 1).collect::<String>())
    }
}

/// Sort rank: episode number from `SxxEyy` / `Eyy` / trailing digits.
fn episode_rank(path: &Path) -> (String, u64) {
    let name = path
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase();
    let digits: Vec<(usize, u64)> = digit_runs(&name);
    // Prefer the run that follows an 'e' (S01E01); else the last run.
    if let Some(&(pos, n)) = digits
        .iter()
        .find(|&&(pos, _)| pos > 0 && name.as_bytes()[pos - 1] == b'e')
    {
        return (name[..pos - 1].to_owned(), n);
    }
    if let Some(&(_, n)) = digits.last() {
        return (String::new(), n);
    }
    (name, 0)
}

/// The episode NUMBER alone (`SxxEyy` / `Eyy` / trailing digits) — the
/// filename-independent identity the --eval matcher falls back to, so GT
/// entries still match when naming differs from the files on disk
/// ("Example Title S01E01.mkv" vs "11.22.63.S01E01.mp4").
fn episode_number(path: &Path) -> Option<u64> {
    let name = path
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase();
    let digits = digit_runs(&name);
    digits
        .iter()
        .find(|&&(pos, _)| pos > 0 && name.as_bytes()[pos - 1] == b'e')
        .or_else(|| digits.last())
        .map(|&(_, n)| n)
}

fn digit_runs(s: &str) -> Vec<(usize, u64)> {
    let mut runs = Vec::new();
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() {
            let start = i;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
            let n: u64 = s[start..i].parse().unwrap_or(0);
            runs.push((start, n));
        } else {
            i += 1;
        }
    }
    runs
}

/// Per-second RMS loudness of s16le mono PCM (the same format the runner
/// extracts) — encoding-robust: energy envelopes survive re-encoding.
fn rms_per_second(pcm: &[u8]) -> Vec<f64> {
    let samples: Vec<i16> = pcm
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| i16::from_le_bytes(*b))
        .collect();
    samples
        .chunks(8000)
        .map(|sec| {
            let sum_sq: f64 = sec.iter().map(|&s| (s as f64 / 32768.0).powi(2)).sum();
            (sum_sq / sec.len().max(1) as f64).sqrt()
        })
        .collect()
}

/// Pearson correlation of two equal-length sequences.
fn pearson(a: &[f64], b: &[f64]) -> f64 {
    let n = a.len();
    let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len().max(1) as f64;
    let (ma, mb) = (mean(a), mean(b));
    let (mut num, mut da, mut db) = (0.0, 0.0, 0.0);
    for i in 0..n {
        num += (a[i] - ma) * (b[i] - mb);
        da += (a[i] - ma).powi(2);
        db += (b[i] - mb).powi(2);
    }
    if da <= 0.0 || db <= 0.0 {
        return 0.0;
    }
    num / (da * db).sqrt()
}

/// `--energy` mode: cross-correlate per-second loudness envelopes.
/// Optional 4th arg = extraction offset seconds (probe closing windows).
async fn energy_probe(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    if args.len() < 2 {
        eprintln!(
            "usage: marker_detect --energy <file1> <file2> [window_seconds] [offset_seconds]"
        );
        std::process::exit(2);
    }
    let a = PathBuf::from(&args[0]);
    let b = PathBuf::from(&args[1]);
    let window = args.get(2).map(|s| s.parse().unwrap_or(300)).unwrap_or(300);
    let offset = args.get(3).map(|s| s.parse().unwrap_or(0.0)).unwrap_or(0.0);

    let runner = FfmpegMarkerAnalysisRunner;
    let ea = rms_per_second(&runner.extract_window(&a, offset, window, None).await?);
    let eb = rms_per_second(&runner.extract_window(&b, offset, window, None).await?);
    println!(
        "loudness envelopes: {}s vs {}s (window {window}s @ +{offset}s)",
        ea.len(),
        eb.len()
    );
    println!(
        "loudness envelopes: {}s vs {}s (window {window}s)",
        ea.len(),
        eb.len()
    );

    let n = ea.len().min(eb.len());
    let mut best_d = 0i64;
    let mut best_r = -1.0f64;
    println!("\n{:>4} {:>8}", "off", "r");
    for d in -60i64..=60 {
        let (mut x, mut y) = (Vec::new(), Vec::new());
        for (t, &va) in ea.iter().enumerate().take(n) {
            let jt = t as i64 + d;
            if jt >= 0 && (jt as usize) < n {
                x.push(va);
                y.push(eb[jt as usize]);
            }
        }
        let r = pearson(&x, &y);
        if r > best_r {
            best_r = r;
            best_d = d;
        }
        if r > 0.5 {
            println!("{d:>4} {r:>8.3}");
        }
    }
    println!("\nbest loudness alignment: d={best_d}s, r={best_r:.3}");
    println!(
        "mean energy: a={:.4} b={:.4} | peak: a={:.4} b={:.4}",
        ea.iter().sum::<f64>() / n as f64,
        eb.iter().sum::<f64>() / n as f64,
        ea.iter().copied().fold(0.0, f64::max),
        eb.iter().copied().fold(0.0, f64::max)
    );
    Ok(())
}

/// `--credits-scan` mode (addendum corpus validation, B.3): run the real
/// structural pipeline — silence hint + blackdetect — over every episode's
/// credits window and print the detected runs + wall time. Ground-truth
/// timestamps (owner-provided) live in the plan doc B.9.5.
async fn credits_scan(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let dir = PathBuf::from(&args[0]);
    // Optional tuning: [pic_th] [pix_th] [min_run] [end_anchor] — defaults
    // match the config (corpus pass, addendum B.3/B.12.5).
    let pic_th: f64 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(0.90);
    let pix_th: f64 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(0.10);
    let min_run: f64 = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(25.0);
    let end_anchor: f64 = args.get(4).and_then(|s| s.parse().ok()).unwrap_or(120.0);
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .map(|e| {
                    matches!(
                        e.to_ascii_lowercase().as_str(),
                        "mp4" | "mkv" | "webm" | "m4v"
                    )
                })
                .unwrap_or(false)
        })
        .collect();
    files.sort_by_key(|p| episode_rank(p));
    println!(
        "credits scan: {}\nstructural_min_run={min_run}s end_anchor={end_anchor}s fps=1.0 silence_hint=false pic_th={pic_th} pix_th={pix_th}\n",
        dir.display()
    );
    let runner = FfmpegMarkerAnalysisRunner;
    println!(
        "{:<42} {:>8} {:>9} {:>7}  {:<30} {:<12}",
        "file", "dur(s)", "credits", "scan(s)", "black run (content time)", "end dist"
    );
    println!("{}", "-".repeat(120));
    for path in &files {
        let duration = probe_duration(path).await?;
        let credits_window = window_pair(
            duration,
            CREDITS_CAP_SECONDS,
            WINDOW_FRACTION,
            CREDITS_CAP_SECONDS,
            WINDOW_FRACTION,
        )
        .1;
        let offset = (duration - credits_window as f64).max(0.0);
        let started = Instant::now();
        // Silence hint OFF — matches the config default (it never fired on the
        // ~120-episode corpus; the end-anchored scan + end-anchor gate make it
        // redundant, and dropping it is the biggest runtime win).
        let search_start = 0.0f64;
        let remaining = credits_window;
        let run = runner
            .detect_black_run(
                path,
                offset + search_start,
                remaining,
                1.0,
                min_run,
                pic_th,
                pix_th,
                pic_th, // diagnostic mode: no two-tier, same threshold for both
            )
            .await
            .ok()
            .flatten();
        let elapsed = started.elapsed();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let (desc, dist_desc) = match run {
            Some(r) => {
                let start = offset + search_start + r.start_seconds;
                let end = offset + search_start + r.end_seconds;
                let dist = (duration - end).max(0.0);
                let verdict = if dist <= end_anchor { "✓" } else { "✗ far" };
                (
                    format!(
                        "[{:.0}s → {:.0}s] ({}s)",
                        start,
                        end,
                        (r.end_seconds - r.start_seconds).round()
                    ),
                    format!("{dist:.0}s {verdict}"),
                )
            }
            None => ("—".into(), "—".into()),
        };
        println!(
            "{:<42} {:>8.0} {:>9} {:>7.2}  {:<30} {:<12}",
            truncate(&name, 42),
            duration,
            credits_window,
            elapsed.as_secs_f64(),
            desc,
            dist_desc
        );
    }
    Ok(())
}

async fn probe_duration(path: &Path) -> Result<f64, Box<dyn std::error::Error>> {
    let out = tokio::process::Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "format=duration",
            "-of",
            "default=nw=1:nk=1",
        ])
        .arg(path)
        .output()
        .await?;
    if !out.status.success() {
        return Err(format!(
            "ffprobe failed for {}: {}",
            path.display(),
            String::from_utf8_lossy(&out.stderr)
        )
        .into());
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    s.parse::<f64>()
        .map_err(|e| format!("bad duration '{s}' for {}: {e}", path.display()).into())
}
