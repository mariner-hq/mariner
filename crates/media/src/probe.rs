//! Technical media probing via `ffprobe`.
//!
//! Parses `ffprobe`'s JSON into [`ProbedTechnicalInfo`], the shape the technical
//! info repository consumes. Only the subprocess and its output live here — no
//! database knowledge. The binary resolves from `PATH` (injectable for tests) and
//! arguments are passed as vectors, never through a shell.

use std::path::Path;
use std::time::Duration;

use async_trait::async_trait;
use serde::Deserialize;
use thiserror::Error;
use tokio_util::sync::CancellationToken;

/// The ffprobe binary name resolved from `PATH` by default.
pub const FFPROBE: &str = "ffprobe";

// --- Probe runner abstraction ---

/// Runs a technical probe for one file.
///
/// Abstracted so the service that owns probing is testable without a real
/// `ffprobe` on `PATH`.
#[async_trait]
pub trait ProbeRunner: Send + Sync {
    /// Probe `path` and return the parsed technical info.
    async fn probe(&self, path: &Path) -> Result<ProbedTechnicalInfo, ProbeError>;

    /// Time-bounded, cancellable probe used by the probe service.
    ///
    /// The default ignores both hints and delegates to [`probe`](Self::probe),
    /// which is correct for test doubles. The real runner overrides it so a
    /// shutdown or timeout stops its `ffprobe` child with a bounded
    /// `SIGTERM`→`SIGKILL` and reaps it, instead of leaving it to `kill_on_drop`.
    async fn probe_managed(
        &self,
        path: &Path,
        _cancel: &CancellationToken,
        _timeout: Duration,
    ) -> Result<ProbedTechnicalInfo, ProbeError> {
        self.probe(path).await
    }
}

/// Default [`ProbeRunner`]: resolves `ffprobe` from `PATH`.
#[derive(Debug, Clone, Default)]
pub struct FfprobeRunner;

#[async_trait]
impl ProbeRunner for FfprobeRunner {
    async fn probe(&self, path: &Path) -> Result<ProbedTechnicalInfo, ProbeError> {
        probe_file(path).await
    }

    async fn probe_managed(
        &self,
        path: &Path,
        cancel: &CancellationToken,
        timeout: Duration,
    ) -> Result<ProbedTechnicalInfo, ProbeError> {
        probe_file_managed(Path::new(FFPROBE), path, cancel, timeout).await
    }
}

// Probing result types (data lives in `mariner-types`)

pub use mariner_types::{
    ProbedAudioTrack, ProbedChapter, ProbedSubtitleTrack, ProbedTechnicalInfo,
};

/// Chapter-title classification — behavior, so it stays out of `mariner-types`.
pub trait ProbedChapterExt {
    /// Classify the chapter title as intro / credits.
    ///
    /// Explicit phrase matching only — never substring semantics, never a
    /// position-based inference. Returns `None` for non-matching titles and for
    /// chapters without an `end_time` (no skip target): a false negative just
    /// means no pill, a false positive would be wrong.
    fn classify(&self) -> Option<mariner_types::MarkerKind>;
}

impl ProbedChapterExt for ProbedChapter {
    fn classify(&self) -> Option<mariner_types::MarkerKind> {
        mariner_types::classify_chapter(self)
    }
}

// --- Error type ----------------------------------------------------------------

/// Errors that can occur when probing a media file with ffprobe.
#[derive(Error, Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ProbeError {
    /// The ffprobe executable could not be spawned (missing, not on PATH, …).
    #[error("ffprobe executable not found: {0}")]
    FfprobeNotFound(String),

    /// ffprobe ran but exited non-zero — the file is unprobeable (missing,
    /// corrupt, or an unsupported container).
    #[error("ffprobe failed (exit {status}): {stderr}")]
    FfprobeFailed {
        /// Exit status description, e.g. "exit status: 1".
        status: String,
        stderr: String,
    },

    /// ffprobe succeeded but its output is not valid JSON.
    #[error("ffprobe output is not valid JSON: {0}")]
    InvalidJson(String),

    /// The probe exceeded its time budget (a hung mount or a corrupt file).
    #[error("ffprobe timed out after {0:?}")]
    TimedOut(Duration),

    /// The probe was cancelled by shutdown.
    #[error("ffprobe probe cancelled")]
    Cancelled,
}

// --- Probing ---

/// Probe a media file with `ffprobe` resolved from `PATH`.
pub async fn probe_file(path: &Path) -> Result<ProbedTechnicalInfo, ProbeError> {
    probe_file_with_ffprobe(Path::new(FFPROBE), path).await
}

/// Probe with a bounded run and a cancellation signal.
///
/// The child is spawned explicitly (not `Command::output`) so shutdown can stop
/// it with `SIGTERM` → bounded `SIGKILL` and reap it. Both pipes are drained
/// concurrently so verbose stderr can never deadlock ffprobe.
pub async fn probe_file_managed(
    ffprobe_path: &Path,
    path: &Path,
    cancel: &CancellationToken,
    timeout_budget: Duration,
) -> Result<ProbedTechnicalInfo, ProbeError> {
    let mut cmd = tokio::process::Command::new(ffprobe_path);
    cmd.args([
        "-v",
        "error",
        "-print_format",
        "json",
        "-show_format",
        "-show_streams",
        "-show_chapters",
    ])
    .arg(path)
    .stdin(std::process::Stdio::null())
    .stdout(std::process::Stdio::piped())
    .stderr(std::process::Stdio::piped())
    .kill_on_drop(true);

    let mut child = cmd.spawn().map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => {
            ProbeError::FfprobeNotFound(ffprobe_path.display().to_string())
        }
        _ => ProbeError::FfprobeFailed {
            status: "spawn error".to_string(),
            stderr: e.to_string(),
        },
    })?;

    let stdout_task = tokio::spawn(read_pipe(child.stdout.take()));
    let stderr_task = tokio::spawn(read_pipe(child.stderr.take()));

    enum Outcome {
        Exited(std::io::Result<std::process::ExitStatus>),
        Cancelled,
        TimedOut,
    }
    let outcome = tokio::select! {
        status = child.wait() => Outcome::Exited(status),
        _ = cancel.cancelled() => Outcome::Cancelled,
        _ = tokio::time::sleep(timeout_budget) => Outcome::TimedOut,
    };

    let status = match outcome {
        Outcome::Exited(Ok(status)) => status,
        Outcome::Exited(Err(error)) => {
            return Err(ProbeError::FfprobeFailed {
                status: "wait error".to_string(),
                stderr: error.to_string(),
            });
        }
        Outcome::Cancelled => {
            stop_and_drain(&mut child, stdout_task, stderr_task).await;
            return Err(ProbeError::Cancelled);
        }
        Outcome::TimedOut => {
            stop_and_drain(&mut child, stdout_task, stderr_task).await;
            return Err(ProbeError::TimedOut(timeout_budget));
        }
    };

    let stdout = stdout_task.await.unwrap_or_default();
    let stderr = stderr_task.await.unwrap_or_default();

    if !status.success() {
        return Err(ProbeError::FfprobeFailed {
            status: status.to_string(),
            stderr: String::from_utf8_lossy(&stderr).trim().to_string(),
        });
    }

    parse_ffprobe_json(&String::from_utf8_lossy(&stdout))
}

/// Stop an interrupted probe child and wait for its pipe-drain tasks.
async fn stop_and_drain(
    child: &mut tokio::process::Child,
    stdout_task: tokio::task::JoinHandle<Vec<u8>>,
    stderr_task: tokio::task::JoinHandle<Vec<u8>>,
) {
    let stopped = crate::process::stop_child(child, crate::process::DEFAULT_STOP_POLICY).await;
    let _ = stdout_task.await;
    let _ = stderr_task.await;
    if !stopped.is_reaped() {
        tracing::warn!(
            outcome = ?stopped,
            "ffprobe child could not be reaped during cancellation"
        );
    }
}

/// Drain one child pipe to EOF (off the caller's task).
async fn read_pipe<R>(pipe: Option<R>) -> Vec<u8>
where
    R: tokio::io::AsyncRead + Unpin,
{
    let mut bytes = Vec::new();
    if let Some(mut pipe) = pipe {
        let _ = tokio::io::AsyncReadExt::read_to_end(&mut pipe, &mut bytes).await;
    }
    bytes
}

/// Measure the duration of the file's FIRST video stream (seconds) — the amount
/// of video an HLS transcode can actually encode. The stored probe's
/// `duration_seconds` is the CONTAINER duration, which can overstate the video end
/// (a longer audio tail, muxer padding); a session anchored between the true video
/// end and the container end makes ffmpeg exit instantly with zero segments,
/// stalling every client. `None` on a failed probe or a stream with no duration.
pub async fn video_stream_duration(path: &Path) -> Option<f64> {
    video_stream_duration_with_ffprobe(Path::new(FFPROBE), path).await
}

/// [`video_stream_duration`] with an injectable ffprobe (tests substitute a stub).
pub async fn video_stream_duration_with_ffprobe(ffprobe_path: &Path, path: &Path) -> Option<f64> {
    // Bounded: an unbounded subprocess here would hang the session-start request,
    // and on the near-end path the retry holds the transcode slot while it waits.
    let output = tokio::time::timeout(
        std::time::Duration::from_secs(15),
        tokio::process::Command::new(ffprobe_path)
            .args([
                "-v",
                "error",
                "-print_format",
                "json",
                "-show_entries",
                "stream=duration",
                "-select_streams",
                "v:0",
            ])
            .arg(path)
            // If the timeout fires the output future is dropped: make the child
            // die with it instead of surviving the session start.
            .kill_on_drop(true)
            .output(),
    )
    .await
    .ok()?
    .ok()?;
    if !output.status.success() {
        return None;
    }
    #[derive(Deserialize)]
    struct StreamEntry {
        /// ffprobe serializes stream durations as strings ("3161.930000").
        #[serde(default)]
        duration: Option<String>,
    }
    #[derive(Deserialize)]
    struct FfprobeOut {
        #[serde(default)]
        streams: Vec<StreamEntry>,
    }
    let out: FfprobeOut = serde_json::from_slice(&output.stdout).ok()?;
    out.streams
        .into_iter()
        .next()?
        .duration
        .and_then(|d| d.parse::<f64>().ok())
        .filter(|d| *d > 0.0)
}

/// Probe a media file using a specific ffprobe executable (tests substitute a
/// stub; a real ffprobe may not exist in CI).
pub async fn probe_file_with_ffprobe(
    ffprobe_path: &Path,
    path: &Path,
) -> Result<ProbedTechnicalInfo, ProbeError> {
    let output = tokio::process::Command::new(ffprobe_path)
        .args([
            "-v",
            "error",
            "-print_format",
            "json",
            "-show_format",
            "-show_streams",
            "-show_chapters",
        ])
        .arg(path)
        .output()
        .await
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => {
                ProbeError::FfprobeNotFound(ffprobe_path.display().to_string())
            }
            _ => ProbeError::FfprobeFailed {
                status: "spawn error".to_string(),
                stderr: e.to_string(),
            },
        })?;

    if !output.status.success() {
        return Err(ProbeError::FfprobeFailed {
            status: output.status.to_string(),
            stderr: String::from_utf8_lossy(&output.stderr).trim().to_string(),
        });
    }

    parse_ffprobe_json(&String::from_utf8_lossy(&output.stdout))
}

/// Parse ffprobe's `-show_format -show_streams` JSON output.
///
/// The summary codec/resolution fields come from the first video and audio
/// stream. Public so tests can exercise the parser with fixture output.
pub fn parse_ffprobe_json(json: &str) -> Result<ProbedTechnicalInfo, ProbeError> {
    let output: FfprobeOutput =
        serde_json::from_str(json).map_err(|e| ProbeError::InvalidJson(e.to_string()))?;

    let mut video_codec = None;
    let mut video_profile = None;
    let mut video_pix_fmt = None;
    let mut color_transfer = None;
    let mut color_primaries = None;
    let mut color_space = None;
    let mut color_range = None;
    let mut mastering_display = None;
    let mut max_content_light_level = None;
    let mut max_frame_average_light_level = None;
    let mut dolby_vision_profile = None;
    let mut dolby_vision_level = None;
    let mut audio_codec = None;
    let mut audio_channels = None;
    let mut audio_sample_rate = None;
    let mut resolution_width = None;
    let mut resolution_height = None;
    let mut video_frame_rate = None;
    let mut audio_tracks = Vec::new();
    let mut subtitle_tracks = Vec::new();
    let mut chapters = Vec::new();

    // `stream` is borrowed from `output.streams` and its `String` fields cannot be
    // moved out of the borrow, so each site clones into the owned result.
    for (ordinal, stream) in output.streams.iter().enumerate() {
        let index = stream.index.unwrap_or(ordinal as i64);
        match stream.codec_type.as_deref() {
            Some("video") => {
                // First video stream defines the summary fields.
                if video_codec.is_none() {
                    video_codec = stream.codec_name.clone();
                    video_profile = stream.profile.clone();
                    video_pix_fmt = stream.pix_fmt.clone();
                    color_transfer = stream.color_transfer.clone();
                    color_primaries = stream.color_primaries.clone();
                    color_space = stream.color_space.clone();
                    color_range = stream.color_range.clone();
                    for side_data in &stream.side_data_list {
                        let kind = side_data
                            .side_data_type
                            .as_deref()
                            .unwrap_or_default()
                            .to_ascii_lowercase();
                        if kind.contains("mastering display") && mastering_display.is_none() {
                            mastering_display = Some(side_data.mastering_json());
                        } else if kind.contains("content light level") {
                            max_content_light_level = side_data.int_field("max_content");
                            max_frame_average_light_level = side_data.int_field("max_average");
                        } else if kind.contains("dovi") && kind.contains("configuration") {
                            dolby_vision_profile = side_data.int_field("dv_profile");
                            dolby_vision_level = side_data.int_field("dv_level");
                        }
                    }
                    resolution_width = stream.width;
                    resolution_height = stream.height;
                    video_frame_rate = stream.avg_frame_rate.as_deref().and_then(parse_frame_rate);
                }
            }
            Some("audio") => {
                // First audio stream defines the summary codec; all audio
                // streams are kept as track rows.
                if audio_codec.is_none() {
                    audio_codec = stream.codec_name.clone();
                    audio_channels = stream.channels;
                    audio_sample_rate = stream
                        .sample_rate
                        .as_deref()
                        .and_then(|r| r.parse::<i64>().ok());
                }
                audio_tracks.push(ProbedAudioTrack {
                    track_index: index,
                    codec: stream.codec_name.clone(),
                    language: stream.tags.language.clone(),
                    channels: stream.channels,
                    title: stream.tags.title.as_deref().map(str::to_owned),
                    is_default: stream.disposition.is_default.unwrap_or_default() != 0,
                    commentary: stream.disposition.comment.unwrap_or_default() != 0,
                    visual_impaired: stream.disposition.visual_impaired.unwrap_or_default() != 0,
                });
            }
            Some("subtitle") => {
                subtitle_tracks.push(ProbedSubtitleTrack {
                    track_index: index,
                    codec: stream.codec_name.clone(),
                    language: stream.tags.language.clone(),
                    title: stream.tags.title.clone(),
                    forced: stream.disposition.forced.unwrap_or(0) != 0,
                    is_default: stream.disposition.is_default.unwrap_or(0) != 0,
                    hearing_impaired: stream.disposition.hearing_impaired.unwrap_or(0) != 0,
                });
            }
            // Data/attachment/unknown streams carry no playback-relevant codec
            // info — ignored.
            _ => {}
        }
    }

    let format = output.format.as_ref();
    for chapter in &output.chapters {
        let start_seconds = chapter
            .start_time
            .as_deref()
            .and_then(|t| t.parse::<f64>().ok());
        let end_seconds = chapter
            .end_time
            .as_deref()
            .and_then(|t| t.parse::<f64>().ok());
        // Chapters without a parseable start are unusable — skip rather than emit
        // a bogus marker.
        if let Some(start_seconds) = start_seconds {
            chapters.push(ProbedChapter {
                start_seconds,
                end_seconds,
                title: chapter.tags.as_ref().and_then(|t| t.title.clone()),
            });
        }
    }

    Ok(ProbedTechnicalInfo {
        container: format.and_then(|f| f.format_name.clone()),
        video_codec,
        video_profile,
        video_pix_fmt,
        color_transfer,
        color_primaries,
        color_space,
        color_range,
        mastering_display,
        max_content_light_level,
        max_frame_average_light_level,
        dolby_vision_profile,
        dolby_vision_level,
        audio_codec,
        audio_channels,
        audio_sample_rate,
        resolution_width,
        resolution_height,
        video_frame_rate,
        duration_seconds: format
            .and_then(|f| f.duration.as_deref())
            .and_then(|d| d.parse::<f64>().ok()),
        audio_tracks,
        subtitle_tracks,
        chapters,
    })
}

/// Parse an ffprobe rational frame rate (e.g. `"24000/1001"`) to a rounded f64.
/// `None` for `0/0`, non-positive, or implausible rates.
fn parse_frame_rate(raw: &str) -> Option<f64> {
    let (num, den) = raw.split_once('/')?;
    let num: f64 = num.trim().parse().ok()?;
    let den: f64 = den.trim().parse().ok()?;
    if num <= 0.0 || den <= 0.0 {
        return None;
    }
    let fps = num / den;
    if !(1.0..=240.0).contains(&fps) {
        return None;
    }
    Some((fps * 1000.0).round() / 1000.0)
}

// --- ffprobe JSON model — only the fields this module consumes -----------------

#[derive(Debug, Deserialize)]
struct FfprobeOutput {
    #[serde(default)]
    streams: Vec<FfprobeStream>,
    format: Option<FfprobeFormat>,
    #[serde(default)]
    chapters: Vec<FfprobeChapter>,
}

#[derive(Debug, Deserialize)]
struct FfprobeStream {
    index: Option<i64>,
    codec_name: Option<String>,
    codec_type: Option<String>,
    width: Option<i64>,
    height: Option<i64>,
    profile: Option<String>,
    pix_fmt: Option<String>,
    color_transfer: Option<String>,
    color_primaries: Option<String>,
    color_space: Option<String>,
    color_range: Option<String>,
    #[serde(default)]
    side_data_list: Vec<FfprobeSideData>,
    channels: Option<i64>,
    /// ffprobe emits frame rate as a rational string, e.g. "24000/1001".
    avg_frame_rate: Option<String>,
    /// ffprobe emits sample rate as a string, e.g. "48000".
    sample_rate: Option<String>,
    #[serde(default)]
    tags: FfprobeTags,
    #[serde(default)]
    disposition: FfprobeDisposition,
}

/// One ffprobe `side_data_list` entry. ffprobe emits heterogeneous objects
/// (mastering display fractions, light levels, DOVI profile); keep the raw map
/// and extract the typed fields by name.
#[derive(Debug, Deserialize)]
struct FfprobeSideData {
    side_data_type: Option<String>,
    #[serde(flatten)]
    fields: serde_json::Map<String, serde_json::Value>,
}

impl FfprobeSideData {
    fn int_field(&self, key: &str) -> Option<i64> {
        match self.fields.get(key)? {
            serde_json::Value::Number(n) => n.as_i64(),
            serde_json::Value::String(s) => s.trim().parse::<i64>().ok(),
            _ => None,
        }
    }

    fn mastering_json(&self) -> String {
        serde_json::Value::Object(self.fields.clone()).to_string()
    }
}

#[derive(Debug, Default, Deserialize)]
struct FfprobeTags {
    #[serde(default)]
    language: Option<String>,
    #[serde(default)]
    title: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct FfprobeDisposition {
    comment: Option<i64>,
    visual_impaired: Option<i64>,
    #[serde(default)]
    forced: Option<i64>,
    #[serde(default, rename = "default")]
    is_default: Option<i64>,
    #[serde(default)]
    hearing_impaired: Option<i64>,
}

#[derive(Debug, Deserialize)]
struct FfprobeFormat {
    format_name: Option<String>,
    /// Emitted as a string by ffprobe (e.g. "123.456000").
    duration: Option<String>,
}

#[derive(Debug, Deserialize)]
struct FfprobeChapter {
    /// ffprobe emits timestamps as strings, e.g. "93.000".
    start_time: Option<String>,
    end_time: Option<String>,
    #[serde(default)]
    tags: Option<FfprobeChapterTags>,
}

#[derive(Debug, Default, Deserialize)]
struct FfprobeChapterTags {
    #[serde(default)]
    title: Option<String>,
}

// --- Tests ---

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::write_fake_ffprobe;
    use std::path::Path;

    /// Representative ffprobe output for a movie: video + two audio tracks
    /// (eng aac stereo, fre ac3 5.1) + one eng subtitle track.
    const MOVIE_FIXTURE_JSON: &str = r#"{
      "streams": [
        {"index": 0, "codec_name": "h264", "codec_type": "video", "width": 1920, "height": 1080, "profile": "High", "pix_fmt": "yuv420p", "color_transfer": "bt709", "color_primaries": "bt709", "color_space": "bt709", "color_range": "tv"},
        {"index": 1, "codec_name": "aac", "codec_type": "audio", "channels": 2, "sample_rate": "48000", "tags": {"language": "eng", "title": "English"}},
        {"index": 2, "codec_name": "ac3", "codec_type": "audio", "channels": 6, "sample_rate": "48000", "tags": {"language": "fre"}},
        {"index": 3, "codec_name": "subrip", "codec_type": "subtitle", "tags": {"language": "eng"}}
      ],
      "format": {"format_name": "matroska,webm", "duration": "123.456000"}
    }"#;

    fn movie_fixture_json() -> String {
        format!("cat <<'EOF'\n{MOVIE_FIXTURE_JSON}\nEOF")
    }

    #[test]
    fn reads_audio_role_and_absolute_stream_index() {
        let probe = parse_ffprobe_json(r#"{"streams":[{"index":7,"codec_type":"audio",
          "tags":{"title":"Alternate"},"disposition":{"comment":1,"visual_impaired":1,"default":1}}]}"#).unwrap();
        let track = &probe.audio_tracks[0];
        assert_eq!(track.track_index, 7);
        assert_eq!(track.title.as_deref(), Some("Alternate"));
        assert!(track.is_default && track.commentary && track.visual_impaired);
    }

    #[test]
    fn parse_ffprobe_json_movie_with_multiple_audio_tracks() {
        let probed = parse_ffprobe_json(MOVIE_FIXTURE_JSON).expect("parse fixture");

        // Summary fields come from the first video/audio stream + format.
        assert_eq!(probed.container.as_deref(), Some("matroska,webm"));
        assert_eq!(probed.video_codec.as_deref(), Some("h264"));
        assert_eq!(probed.video_profile.as_deref(), Some("High"));
        assert_eq!(probed.video_pix_fmt.as_deref(), Some("yuv420p"));
        assert_eq!(probed.color_transfer.as_deref(), Some("bt709"));
        assert_eq!(probed.color_primaries.as_deref(), Some("bt709"));
        assert_eq!(probed.color_space.as_deref(), Some("bt709"));
        assert_eq!(probed.color_range.as_deref(), Some("tv"));
        assert_eq!(probed.audio_codec.as_deref(), Some("aac"));
        assert_eq!(probed.audio_channels, Some(2));
        assert_eq!(probed.audio_sample_rate, Some(48000));
        assert_eq!(probed.resolution_width, Some(1920));
        assert_eq!(probed.resolution_height, Some(1080));
        assert_eq!(probed.duration_seconds, Some(123.456));

        // Every audio stream is kept as a track row, in stream order.
        assert_eq!(probed.audio_tracks.len(), 2);
        assert_eq!(probed.audio_tracks[0].track_index, 1);
        assert_eq!(probed.audio_tracks[0].codec.as_deref(), Some("aac"));
        assert_eq!(probed.audio_tracks[0].language.as_deref(), Some("eng"));
        assert_eq!(probed.audio_tracks[0].channels, Some(2));
        assert_eq!(probed.audio_tracks[1].track_index, 2);
        assert_eq!(probed.audio_tracks[1].codec.as_deref(), Some("ac3"));
        assert_eq!(probed.audio_tracks[1].language.as_deref(), Some("fre"));
        assert_eq!(probed.audio_tracks[1].channels, Some(6));

        assert_eq!(probed.subtitle_tracks.len(), 1);
        assert_eq!(probed.subtitle_tracks[0].track_index, 3);
        assert_eq!(probed.subtitle_tracks[0].codec.as_deref(), Some("subrip"));
        assert_eq!(probed.subtitle_tracks[0].language.as_deref(), Some("eng"));
    }

    #[test]
    fn parse_ffprobe_json_hdr_side_data_and_color_fields() {
        let json = r#"{
          "streams": [
            {"index": 0, "codec_name": "hevc", "codec_type": "video",
             "width": 3840, "height": 2160, "profile": "Main 10", "pix_fmt": "yuv420p10le",
             "color_transfer": "smpte2084", "color_primaries": "bt2020",
             "color_space": "bt2020nc", "color_range": "tv",
             "side_data_list": [
               {"side_data_type": "Mastering display metadata",
                "red_x": "34000/50000", "red_y": "16000/50000",
                "green_x": "13250/50000", "green_y": "34500/50000",
                "blue_x": "7500/50000", "blue_y": "3000/50000",
                "white_point_x": "15635/50000", "white_point_y": "16450/50000",
                "min_luminance": "50/10000", "max_luminance": "10000000/10000"},
               {"side_data_type": "Content light level metadata",
                "max_content": 1000, "max_average": 400},
               {"side_data_type": "DOVI configuration record",
                "dv_profile": 8, "dv_level": 6}
             ]}
          ],
          "format": {"format_name": "mov,mp4,m4a,3gp,3g2,mj2", "duration": "60.0"}
        }"#;
        let probed = parse_ffprobe_json(json).expect("parse HDR fixture");
        assert_eq!(probed.video_pix_fmt.as_deref(), Some("yuv420p10le"));
        assert_eq!(probed.color_space.as_deref(), Some("bt2020nc"));
        assert_eq!(probed.color_range.as_deref(), Some("tv"));
        assert_eq!(probed.max_content_light_level, Some(1000));
        assert_eq!(probed.max_frame_average_light_level, Some(400));
        assert_eq!(probed.dolby_vision_profile, Some(8));
        assert_eq!(probed.dolby_vision_level, Some(6));
        let mastering = probed.mastering_display.expect("mastering display JSON");
        assert!(mastering.contains("34000/50000"));
        assert!(mariner_types::is_hdr_transfer(
            probed.color_transfer.as_deref()
        ));
        assert!(mariner_types::is_high_bit_depth_pix_fmt(
            probed.video_pix_fmt.as_deref()
        ));
    }

    #[test]
    fn parse_ffprobe_json_music_file_without_video() {
        let json = r#"{
          "streams": [
            {"index": 0, "codec_name": "flac", "codec_type": "audio", "channels": 2, "tags": {"language": "eng"}}
          ],
          "format": {"format_name": "flac", "duration": "214.500000"}
        }"#;

        let probed = parse_ffprobe_json(json).expect("parse fixture");
        assert_eq!(probed.container.as_deref(), Some("flac"));
        assert_eq!(probed.video_codec, None);
        assert_eq!(probed.resolution_width, None);
        assert_eq!(probed.resolution_height, None);
        assert_eq!(probed.audio_codec.as_deref(), Some("flac"));
        assert_eq!(probed.duration_seconds, Some(214.5));
        assert_eq!(probed.audio_tracks.len(), 1);
        assert!(probed.subtitle_tracks.is_empty());
    }

    #[test]
    fn parse_ffprobe_json_missing_optional_fields_yield_nulls() {
        // Minimal output: a stream with no codec info and no format section.
        let probed = parse_ffprobe_json(r#"{"streams": [{"index": 0, "codec_type": "audio"}]}"#)
            .expect("parse minimal fixture");

        assert_eq!(probed.container, None);
        assert_eq!(probed.video_codec, None);
        assert_eq!(probed.video_profile, None);
        assert_eq!(probed.video_pix_fmt, None);
        assert_eq!(probed.color_transfer, None);
        assert_eq!(probed.color_primaries, None);
        assert_eq!(probed.color_space, None);
        assert_eq!(probed.color_range, None);
        assert_eq!(probed.mastering_display, None);
        assert_eq!(probed.max_content_light_level, None);
        assert_eq!(probed.dolby_vision_profile, None);
        assert_eq!(probed.audio_codec, None);
        assert_eq!(probed.audio_channels, None);
        assert_eq!(probed.audio_sample_rate, None);
        assert_eq!(probed.resolution_width, None);
        assert_eq!(probed.resolution_height, None);
        assert_eq!(probed.duration_seconds, None);
        assert_eq!(probed.audio_tracks.len(), 1);
        assert_eq!(probed.audio_tracks[0].codec, None);
        assert_eq!(probed.audio_tracks[0].language, None);
        assert_eq!(probed.audio_tracks[0].channels, None);
    }

    #[test]
    fn parse_ffprobe_json_ignores_non_media_streams() {
        let json = r#"{
          "streams": [
            {"index": 0, "codec_name": "h264", "codec_type": "video", "width": 640, "height": 360},
            {"index": 1, "codec_name": "mjpeg", "codec_type": "video", "width": 600, "height": 600},
            {"index": 2, "codec_name": "bin_data", "codec_type": "data"}
          ],
          "format": {"format_name": "mov,mp4,m4a,3gp,3g2,mj2", "duration": "5.000000"}
        }"#;

        let probed = parse_ffprobe_json(json).expect("parse fixture");
        // Only the first video stream defines the summary; data streams are ignored.
        assert_eq!(probed.video_codec.as_deref(), Some("h264"));
        assert_eq!(probed.resolution_width, Some(640));
        assert!(probed.audio_tracks.is_empty());
        assert!(probed.subtitle_tracks.is_empty());
    }

    #[test]
    fn parse_ffprobe_json_invalid_json_returns_named_error() {
        let err = parse_ffprobe_json("this is not json").expect_err("must fail");
        assert!(matches!(err, ProbeError::InvalidJson(_)));
    }

    #[tokio::test]
    async fn probe_file_with_ffprobe_runs_binary_and_parses_output() {
        let _guard = crate::SUBPROCESS_TEST_LOCK.lock().await;
        let tmp = tempfile::tempdir().expect("tempdir");
        let fake = write_fake_ffprobe(tmp.path(), &movie_fixture_json());

        let probed = probe_file_with_ffprobe(&fake, Path::new("/media/movie.mkv"))
            .await
            .expect("probe should succeed");

        assert_eq!(probed.container.as_deref(), Some("matroska,webm"));
        assert_eq!(probed.video_codec.as_deref(), Some("h264"));
        assert_eq!(probed.audio_tracks.len(), 2);
        assert_eq!(probed.subtitle_tracks.len(), 1);
    }

    #[tokio::test]
    async fn probe_file_with_ffprobe_unprobeable_file_returns_named_error() {
        let _guard = crate::SUBPROCESS_TEST_LOCK.lock().await;
        let tmp = tempfile::tempdir().expect("tempdir");
        // Fake ffprobe that fails like a real one would on a corrupt/missing file.
        let fake = write_fake_ffprobe(
            tmp.path(),
            "echo 'ffprobe: error opening input: No such file or directory' >&2\nexit 1",
        );

        let err = probe_file_with_ffprobe(&fake, Path::new("/media/broken.mkv"))
            .await
            .expect_err("probe must fail");
        assert!(matches!(err, ProbeError::FfprobeFailed { .. }));
    }

    #[tokio::test]
    async fn probe_file_with_ffprobe_missing_binary_returns_named_error() {
        let _guard = crate::SUBPROCESS_TEST_LOCK.lock().await;
        let missing = Path::new("/nonexistent/ffprobe");
        let err = probe_file_with_ffprobe(missing, Path::new("/media/movie.mkv"))
            .await
            .expect_err("probe must fail");
        assert!(matches!(err, ProbeError::FfprobeNotFound(_)));
    }

    #[tokio::test]
    async fn video_stream_duration_reads_the_first_video_stream() {
        let _guard = crate::SUBPROCESS_TEST_LOCK.lock().await;
        let tmp = tempfile::tempdir().expect("tempdir");
        // The near-end anchor helper queries `stream=duration` of `v:0` only;
        // the fake prints the shape that invocation expects.
        let fake = write_fake_ffprobe(
            tmp.path(),
            "echo '{\"streams\":[{\"duration\":\"3161.930000\"}]}'",
        );

        let duration = video_stream_duration_with_ffprobe(&fake, Path::new("/media/movie.mkv"))
            .await
            .expect("probe should succeed");
        assert!((duration - 3_161.93).abs() < 0.001);
    }

    #[tokio::test]
    async fn video_stream_duration_returns_none_when_the_probe_fails() {
        let _guard = crate::SUBPROCESS_TEST_LOCK.lock().await;
        let tmp = tempfile::tempdir().expect("tempdir");
        let fake = write_fake_ffprobe(tmp.path(), "echo boom >&2\nexit 1");

        let duration =
            video_stream_duration_with_ffprobe(&fake, Path::new("/media/movie.mkv")).await;
        assert!(
            duration.is_none(),
            "a failed probe yields no video duration"
        );
    }

    #[test]
    fn parse_ffprobe_json_parses_chapters() {
        let json = r#"{
          "streams": [
            {"index": 0, "codec_name": "h264", "codec_type": "video"}
          ],
          "format": {"format_name": "matroska,webm", "duration": "3600.000000"},
          "chapters": [
            {"id": 0, "start_time": "0.000", "end_time": "93.000", "tags": {"title": "Opening Credits"}},
            {"id": 1, "start_time": "93.000", "end_time": "3400.000", "tags": {"title": "Main Feature"}},
            {"id": 2, "start_time": "3400.000", "end_time": "3600.000", "tags": {"title": "End Credits"}}
          ]
        }"#;

        let probed = parse_ffprobe_json(json).expect("parse fixture");
        assert_eq!(probed.chapters.len(), 3);
        assert_eq!(probed.chapters[0].start_seconds, 0.0);
        assert_eq!(probed.chapters[0].end_seconds, Some(93.0));
        assert_eq!(probed.chapters[0].title.as_deref(), Some("Opening Credits"));
        assert_eq!(probed.chapters[2].start_seconds, 3400.0);
    }

    #[test]
    fn parse_ffprobe_json_chapter_edge_cases() {
        // No chapters key at all, a chapter without tags, a chapter without an
        // end_time, and an unparseable start_time (skipped).
        let json = r#"{
          "streams": [],
          "format": {"format_name": "mp4", "duration": "600.000000"},
          "chapters": [
            {"id": 0, "start_time": "0.000", "end_time": "60.000"},
            {"id": 1, "start_time": "60.000", "tags": {"title": "Point Chapter"}},
            {"id": 2, "start_time": "not-a-time", "tags": {"title": "Broken"}}
          ]
        }"#;

        let probed = parse_ffprobe_json(json).expect("parse fixture");
        assert_eq!(probed.chapters.len(), 2);
        assert_eq!(probed.chapters[0].title, None);
        assert_eq!(probed.chapters[1].start_seconds, 60.0);
        assert_eq!(probed.chapters[1].end_seconds, None);
    }

    #[test]
    fn classify_uses_conservative_phrase_matching() {
        use mariner_types::MarkerKind;

        let chapter = |start: f64, end: Option<f64>, title: Option<&str>| ProbedChapter {
            start_seconds: start,
            end_seconds: end,
            title: title.map(str::to_owned),
        };

        // Intro phrases (word-boundary) and the exact "opening" title.
        assert_eq!(
            chapter(0.0, Some(90.0), Some("Opening Credits")).classify(),
            Some(MarkerKind::Intro)
        );
        assert_eq!(
            chapter(0.0, Some(90.0), Some("Main Title")).classify(),
            Some(MarkerKind::Intro)
        );
        assert_eq!(
            chapter(0.0, Some(90.0), Some("intro")).classify(),
            Some(MarkerKind::Intro)
        );
        assert_eq!(
            chapter(0.0, Some(90.0), Some("Opening")).classify(),
            Some(MarkerKind::Intro)
        );

        // Credits phrases and the exact "end"/"closing" titles.
        assert_eq!(
            chapter(0.0, Some(90.0), Some("End Credits")).classify(),
            Some(MarkerKind::Credits)
        );
        assert_eq!(
            chapter(0.0, Some(90.0), Some("Credits")).classify(),
            Some(MarkerKind::Credits)
        );
        // "The End" is a whole-title "end" mismatch — never guessed.
        assert_eq!(chapter(0.0, Some(90.0), Some("The End")).classify(), None);
        assert_eq!(
            chapter(0.0, Some(90.0), Some("closing")).classify(),
            Some(MarkerKind::Credits)
        );

        // Never guesses: substring matches are not enough.
        assert_eq!(chapter(0.0, Some(90.0), Some("Endurance")).classify(), None);
        assert_eq!(
            chapter(0.0, Some(90.0), Some("Opening Scene")).classify(),
            None
        );
        assert_eq!(chapter(0.0, Some(90.0), Some("Chapter 1")).classify(), None);
        assert_eq!(
            chapter(0.0, Some(90.0), Some("The End? (Part 1)")).classify(),
            None
        );
        assert_eq!(chapter(0.0, Some(90.0), None).classify(), None);
        assert_eq!(chapter(0.0, Some(90.0), Some("")).classify(), None);

        // No end_time → never classified (no skip target, D-4).
        assert_eq!(chapter(0.0, None, Some("End Credits")).classify(), None);

        // Case/punctuation normalization.
        assert_eq!(
            chapter(0.0, Some(90.0), Some("opening.credits!")).classify(),
            Some(MarkerKind::Intro)
        );
        assert_eq!(
            chapter(0.0, Some(90.0), Some("MAIN TITLE")).classify(),
            Some(MarkerKind::Intro)
        );
    }

    /// R1: a probe interrupted by shutdown stops its ffprobe child with a
    /// bounded SIGTERM→SIGKILL and reaps it.
    #[tokio::test]
    async fn managed_probe_stops_and_reaps_the_child_on_cancel() {
        let dir = tempfile::tempdir().expect("tempdir");
        let pid_file = dir.path().join("pid");
        let script = write_fake_ffprobe(
            dir.path(),
            &format!(
                "echo $$ > {}\ntrap '' TERM\nwhile :; do sleep 0.05; done",
                pid_file.display()
            ),
        );
        let source = dir.path().join("movie.mkv");
        tokio::fs::write(&source, b"x").await.expect("fixture");

        let cancel = CancellationToken::new();
        let probe_cancel = cancel.clone();
        let task = tokio::spawn(async move {
            probe_file_managed(&script, &source, &probe_cancel, Duration::from_secs(30)).await
        });
        // Wait for the script to install its trap and publish its pid.
        let mut pid = None;
        for _ in 0..500 {
            if let Ok(text) = tokio::fs::read_to_string(&pid_file).await {
                pid = text.trim().parse::<u32>().ok();
                if pid.is_some() {
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let pid = pid.expect("fake ffprobe published its pid");

        cancel.cancel();
        let result = tokio::time::timeout(Duration::from_secs(8), task)
            .await
            .expect("the probe must stop within the bounded grace")
            .expect("join");
        assert!(
            matches!(result, Err(ProbeError::Cancelled)),
            "cancel maps to ProbeError::Cancelled: {result:?}"
        );
        // SAFETY: signal 0 probes a pid we spawned; no signal is delivered.
        let rc = unsafe { libc::kill(pid as i32, 0) };
        assert_ne!(rc, 0, "the ffprobe child must be reaped, not orphaned");
    }

    /// R1: the probe's own timeout stops and reaps the child too (the outer
    /// service-level bound is a safety net, not the primary mechanism).
    #[tokio::test]
    async fn managed_probe_times_out_and_reaps_the_child() {
        let dir = tempfile::tempdir().expect("tempdir");
        let pid_file = dir.path().join("pid");
        let script = write_fake_ffprobe(
            dir.path(),
            &format!(
                "echo $$ > {}\ntrap '' TERM\nwhile :; do sleep 0.05; done",
                pid_file.display()
            ),
        );
        let source = dir.path().join("movie.mkv");
        tokio::fs::write(&source, b"x").await.expect("fixture");

        let task = tokio::spawn(async move {
            let cancel = CancellationToken::new();
            probe_file_managed(&script, &source, &cancel, Duration::from_millis(150)).await
        });
        let mut pid = None;
        for _ in 0..500 {
            if let Ok(text) = tokio::fs::read_to_string(&pid_file).await {
                pid = text.trim().parse::<u32>().ok();
                if pid.is_some() {
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let pid = pid.expect("fake ffprobe published its pid");

        let result = tokio::time::timeout(Duration::from_secs(8), task)
            .await
            .expect("the timeout must resolve within the bounded stop")
            .expect("join");
        assert!(
            matches!(result, Err(ProbeError::TimedOut(_))),
            "timeout maps to ProbeError::TimedOut: {result:?}"
        );
        // SAFETY: signal 0 probes a pid we spawned; no signal is delivered.
        let rc = unsafe { libc::kill(pid as i32, 0) };
        assert_ne!(rc, 0, "the timed-out ffprobe child must be reaped");
    }
}
