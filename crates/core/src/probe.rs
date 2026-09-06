//! Technical media probing via `ffprobe`.
//!
//! Probes a media file on disk and parses ffprobe's JSON output into the
//! schema-shaped [`ProbedTechnicalInfo`] struct consumed by the
//! `models::technical_info` repository. This module only talks to the
//! subprocess and parses its output — it has no database knowledge.
//!
//! # Host dependency
//!
//! `ffprobe` is a required host dependency. The binary is resolved from
//! `PATH` by default; the executable path is injectable for tests.
//!
//! # Command safety
//!
//! The probe uses `tokio::process::Command` with explicit argument vectors —
//! no shell, no string interpolation, the file path is passed as a single
//! argument. This is the same command-construction rule the ffmpeg
//! transcoding pipeline commits to.
//!
//! # Runtime safety
//!
//! `tokio::process::Command` is async, so it never blocks executor threads
//! when called from async contexts.

use std::path::Path;

use async_trait::async_trait;
use serde::Deserialize;
use thiserror::Error;

/// The ffprobe binary name resolved from `PATH` by default.
pub const FFPROBE: &str = "ffprobe";

// ---------------------------------------------------------------------------
// Probe runner abstraction
// ---------------------------------------------------------------------------

/// Runs a technical probe for one file.
///
/// Abstracted so the enrichment service (which owns probing) can be tested
/// without a real `ffprobe` on `PATH` — the same injection style as metadata
/// providers. The default implementation is [`FfprobeRunner`].
#[async_trait]
pub trait ProbeRunner: Send + Sync {
    /// Probe `path` and return the parsed technical info.
    async fn probe(&self, path: &Path) -> Result<ProbedTechnicalInfo, ProbeError>;
}

/// Default [`ProbeRunner`]: resolves `ffprobe` from `PATH`.
#[derive(Debug, Clone, Default)]
pub struct FfprobeRunner;

#[async_trait]
impl ProbeRunner for FfprobeRunner {
    async fn probe(&self, path: &Path) -> Result<ProbedTechnicalInfo, ProbeError> {
        probe_file(path).await
    }
}

// ---------------------------------------------------------------------------
// Probing result types
// ---------------------------------------------------------------------------

/// Probed technical data for one media file — the data stored across
/// `media_technical_info`, `media_audio_tracks` and `media_subtitle_tracks`.
#[derive(Debug, Clone, PartialEq)]
pub struct ProbedTechnicalInfo {
    /// Container format as reported by ffprobe's `format.format_name`
    /// (e.g. "matroska,webm", "mov,mp4,m4a,3gp,3g2,mj2").
    pub container: Option<String>,
    /// Codec of the primary (first) video stream, e.g. "h264".
    pub video_codec: Option<String>,
    /// Profile of the primary video stream, e.g. "High", "Main 10" (10-bit).
    pub video_profile: Option<String>,
    /// Pixel format of the primary video stream, e.g. "yuv420p", "yuv420p10le".
    pub video_pix_fmt: Option<String>,
    /// HDR transfer characteristic of the primary video stream
    /// ("smpte2084"/"arib-std-b67" = HDR), when reported.
    pub color_transfer: Option<String>,
    /// Color primaries of the primary video stream, when reported.
    pub color_primaries: Option<String>,
    /// Codec of the primary (first) audio stream, e.g. "aac".
    pub audio_codec: Option<String>,
    /// Channel count of the primary audio stream, e.g. 6 for 5.1.
    pub audio_channels: Option<i64>,
    /// Sample rate (Hz) of the primary audio stream, e.g. 48000.
    pub audio_sample_rate: Option<i64>,
    /// Width of the primary video stream in pixels.
    pub resolution_width: Option<i64>,
    /// Height of the primary video stream in pixels.
    pub resolution_height: Option<i64>,
    /// Total duration in seconds, fractional (from `format.duration`).
    pub duration_seconds: Option<f64>,
    /// Every audio stream in the file, in stream order.
    pub audio_tracks: Vec<ProbedAudioTrack>,
    /// Every subtitle stream in the file, in stream order.
    pub subtitle_tracks: Vec<ProbedSubtitleTrack>,
    /// Every embedded chapter in the file, in chapter order (ffprobe
    /// `-show_chapters`). Empty when the container has no chapters.
    pub chapters: Vec<ProbedChapter>,
}

impl Default for ProbedTechnicalInfo {
    /// An empty probe (no optional data, no tracks) — the base most fixtures
    /// and tests start from via `..ProbedTechnicalInfo::default()`.
    fn default() -> Self {
        ProbedTechnicalInfo {
            container: None,
            video_codec: None,
            video_profile: None,
            video_pix_fmt: None,
            color_transfer: None,
            color_primaries: None,
            audio_codec: None,
            audio_channels: None,
            audio_sample_rate: None,
            resolution_width: None,
            resolution_height: None,
            duration_seconds: None,
            audio_tracks: Vec::new(),
            subtitle_tracks: Vec::new(),
            chapters: Vec::new(),
        }
    }
}

/// A single audio stream probed from the file.
#[derive(Debug, Clone, PartialEq)]
pub struct ProbedAudioTrack {
    /// The stream index as reported by ffprobe (unique per file).
    pub track_index: i64,
    /// Codec identifier, e.g. "aac", "ac3", "flac".
    pub codec: Option<String>,
    /// ISO 639 language tag from the stream's tags, if reported.
    pub language: Option<String>,
    /// Channel count, if reported.
    pub channels: Option<i64>,
}

/// A single subtitle stream probed from the file.
#[derive(Debug, Clone, PartialEq)]
pub struct ProbedSubtitleTrack {
    /// The stream index as reported by ffprobe (unique per file).
    pub track_index: i64,
    /// Codec identifier, e.g. "subrip", "ass", "hdmv_pgs_subtitle".
    pub codec: Option<String>,
    /// ISO 639 language tag from the stream's tags, if reported.
    pub language: Option<String>,
}

/// One embedded chapter probed from the file (`ffprobe -show_chapters`).
///
/// Chapter timestamps are absolute content times. `end_time` may be absent
/// for point-like chapters — such chapters can never be classified as an
/// intro/credits skip marker (no skip target, D-4).
#[derive(Debug, Clone, PartialEq)]
pub struct ProbedChapter {
    /// Absolute start time in seconds (from `start_time`).
    pub start_seconds: f64,
    /// Absolute end time in seconds (from `end_time`), when ffprobe reported one.
    pub end_seconds: Option<f64>,
    /// The chapter's title from `tags.title`, if any.
    pub title: Option<String>,
}

impl ProbedChapter {
    /// Classify the chapter title as intro / credits per the D-3 phrase table.
    ///
    /// Explicit phrase matching only — never substring semantics, and never a
    /// position-based inference. Returns `None` (a plain chapter) for
    /// non-matching titles and for chapters without an `end_time` (no skip
    /// target). False negatives are fine (no pill); false positives are not.
    pub fn classify(&self) -> Option<crate::models::MarkerKind> {
        use crate::models::MarkerKind;
        let title = self.title.as_deref()?;
        self.end_seconds?;
        let normalized = normalize_chapter_title(title);
        if normalized.is_empty() {
            return None;
        }
        let words: Vec<&str> = normalized.split(' ').collect();
        let contains = |phrase: &str| {
            words
                .windows(phrase.split(' ').count())
                .any(|w| w.iter().copied().eq(phrase.split(' ')))
        };
        let is_exact = |phrase: &str| normalized == phrase;

        const INTRO_PHRASES: [&str; 5] = [
            "opening credits",
            "opening titles",
            "title sequence",
            "main title",
            "intro",
        ];
        const CREDITS_PHRASES: [&str; 5] = [
            "end credits",
            "closing credits",
            "end titles",
            "closing titles",
            "credits",
        ];

        if INTRO_PHRASES.iter().any(|p| contains(p)) || is_exact("opening") {
            Some(MarkerKind::Intro)
        } else if CREDITS_PHRASES.iter().any(|p| contains(p))
            || is_exact("end")
            || is_exact("closing")
        {
            Some(MarkerKind::Credits)
        } else {
            None
        }
    }
}

/// Lowercase and collapse runs of non-alphanumeric characters to single
/// spaces, so "Opening Credits" and "opening.credits" both normalize to
/// "opening credits".
fn normalize_chapter_title(title: &str) -> String {
    let mut out = String::with_capacity(title.len());
    let mut pending_space = false;
    for ch in title.chars() {
        if ch.is_alphanumeric() {
            if pending_space && !out.is_empty() {
                out.push(' ');
            }
            pending_space = false;
            out.extend(ch.to_lowercase());
        } else {
            pending_space = true;
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Error type
// ---------------------------------------------------------------------------

/// Errors that can occur when probing a media file with ffprobe.
#[derive(Error, Debug, Clone, PartialEq, Eq)]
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
        /// ffprobe's stderr output (may be empty).
        stderr: String,
    },

    /// ffprobe succeeded but its output is not valid JSON.
    #[error("ffprobe output is not valid JSON: {0}")]
    InvalidJson(String),
}

// ---------------------------------------------------------------------------
// Probing
// ---------------------------------------------------------------------------

/// Probe a media file with `ffprobe` resolved from `PATH`.
pub async fn probe_file(path: &Path) -> Result<ProbedTechnicalInfo, ProbeError> {
    probe_file_with_ffprobe(Path::new(FFPROBE), path).await
}

/// Measure the duration of the file's FIRST video stream (seconds) — the
/// amount of video an HLS transcode can actually encode. The stored probe's
/// `duration_seconds` is the CONTAINER duration (`format.duration`), which
/// can overstate the video end (a longer audio tail, muxer padding): an HLS
/// session anchored between the true video end and the container end makes
/// ffmpeg exit immediately with zero segments, "completing" instantly and
/// stalling every client at loading. Near-end session anchors are bounded by
/// this instead (see `services::hls`). `None` when the probe fails or the
/// stream reports no duration — callers fall back to the container duration.
pub async fn video_stream_duration(path: &Path) -> Option<f64> {
    video_stream_duration_with_ffprobe(Path::new(FFPROBE), path).await
}

/// [`video_stream_duration`] with an injectable ffprobe executable (tests
/// substitute a stub binary; a real ffprobe may not exist in CI).
pub async fn video_stream_duration_with_ffprobe(ffprobe_path: &Path, path: &Path) -> Option<f64> {
    // Bounded like the trickplay runner's `resolve_video_stream` probe — an
    // unbounded subprocess here would hang the session-start request (and, on
    // the near-end path, the retry holds the transcode slot while it waits).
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

/// Probe a media file using a specific ffprobe executable.
///
/// `ffprobe_path` is injectable so tests can substitute a stub binary (a real
/// ffprobe may not exist in CI). Production callers use [`probe_file`].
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
/// Public so tests can exercise the parser directly with fixture output; the
/// summary codec/resolution fields come from the first video/audio stream.
pub fn parse_ffprobe_json(json: &str) -> Result<ProbedTechnicalInfo, ProbeError> {
    let output: FfprobeOutput =
        serde_json::from_str(json).map_err(|e| ProbeError::InvalidJson(e.to_string()))?;

    let mut video_codec = None;
    let mut video_profile = None;
    let mut video_pix_fmt = None;
    let mut color_transfer = None;
    let mut color_primaries = None;
    let mut audio_codec = None;
    let mut audio_channels = None;
    let mut audio_sample_rate = None;
    let mut resolution_width = None;
    let mut resolution_height = None;
    let mut audio_tracks = Vec::new();
    let mut subtitle_tracks = Vec::new();
    let mut chapters = Vec::new();

    // `stream` is borrowed from `output.streams`; its `String` fields cannot be
    // moved out of the borrow, so each site clones them into the owned result.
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
                    resolution_width = stream.width;
                    resolution_height = stream.height;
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
                });
            }
            Some("subtitle") => {
                subtitle_tracks.push(ProbedSubtitleTrack {
                    track_index: index,
                    codec: stream.codec_name.clone(),
                    language: stream.tags.language.clone(),
                });
            }
            // Data/attachment/unknown streams carry no playback-relevant
            // codec info for direct-play decisions — ignored.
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
        // Chapters without a parseable start are unusable — skip them rather
        // than emitting a bogus marker.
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
        audio_codec,
        audio_channels,
        audio_sample_rate,
        resolution_width,
        resolution_height,
        duration_seconds: format
            .and_then(|f| f.duration.as_deref())
            .and_then(|d| d.parse::<f64>().ok()),
        audio_tracks,
        subtitle_tracks,
        chapters,
    })
}

// ---------------------------------------------------------------------------
// ffprobe JSON model — only the fields this module consumes
// ---------------------------------------------------------------------------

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
    channels: Option<i64>,
    /// ffprobe emits sample rate as a string, e.g. "48000".
    sample_rate: Option<String>,
    #[serde(default)]
    tags: FfprobeTags,
}

#[derive(Debug, Default, Deserialize)]
struct FfprobeTags {
    #[serde(default)]
    language: Option<String>,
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

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::write_fake_ffprobe;
    use std::path::Path;

    /// Representative ffprobe output for a movie: video + two audio tracks
    /// (eng aac stereo, fre ac3 5.1) + one eng subtitle track.
    const MOVIE_FIXTURE_JSON: &str = r#"{
      "streams": [
        {"index": 0, "codec_name": "h264", "codec_type": "video", "width": 1920, "height": 1080, "profile": "High", "pix_fmt": "yuv420p", "color_transfer": "bt709", "color_primaries": "bt709"},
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
    fn parse_ffprobe_json_movie_with_multiple_audio_tracks() {
        let probed = parse_ffprobe_json(MOVIE_FIXTURE_JSON).expect("parse fixture");

        // Summary fields come from the first video/audio stream + format.
        assert_eq!(probed.container.as_deref(), Some("matroska,webm"));
        assert_eq!(probed.video_codec.as_deref(), Some("h264"));
        assert_eq!(probed.video_profile.as_deref(), Some("High"));
        assert_eq!(probed.video_pix_fmt.as_deref(), Some("yuv420p"));
        assert_eq!(probed.color_transfer.as_deref(), Some("bt709"));
        assert_eq!(probed.color_primaries.as_deref(), Some("bt709"));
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
        let missing = Path::new("/nonexistent/ffprobe");
        let err = probe_file_with_ffprobe(missing, Path::new("/media/movie.mkv"))
            .await
            .expect_err("probe must fail");
        assert!(matches!(err, ProbeError::FfprobeNotFound(_)));
    }

    #[tokio::test]
    async fn video_stream_duration_reads_the_first_video_stream() {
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
        use crate::models::MarkerKind;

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
}
