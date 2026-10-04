//! Subtitle discovery, extraction, and WebVTT conversion.
//!
//! Spawns `ffprobe` to enumerate embedded subtitle streams (with forced /
//! default disposition flags) and `ffmpeg` to extract embedded tracks to
//! standalone files and convert SRT/ASS sources to WebVTT. This module only
//! talks to the subprocesses and parses their output — it has no database
//! knowledge. The on-demand orchestration (discover once, extract once,
//! convert once, serve the cached file) lives in
//! the on-demand orchestration lives in the core subtitle service.
//!
//! # Host dependency
//!
//! `ffprobe` and `ffmpeg` are required host dependencies. Both binaries are
//! resolved from `PATH` by default; the executable paths are injectable for
//! tests.
//!
//! # Command safety
//!
//! Both subprocess calls use `tokio::process::Command` with explicit argument
//! vectors — no shell, no string interpolation, file paths are passed as
//! single arguments. Same command-construction rule as [`crate::probe`] and
//! [`crate::transcode`].
//!
//! # Runtime safety
//!
//! `tokio::process::Command` is async, so it never blocks executor threads
//! when called from async contexts.

use std::path::Path;

use async_trait::async_trait;
use serde::Deserialize;
use thiserror::Error;

// Imports for the test-only recording runner (gated so production builds
// never compile it).
#[cfg(any(test, feature = "test-utils"))]
use std::sync::{atomic::AtomicUsize, Arc};

/// The ffprobe binary name resolved from `PATH` by default.
pub const FFPROBE: &str = "ffprobe";

/// The ffmpeg binary name resolved from `PATH` by default.
pub const FFMPEG: &str = "ffmpeg";

// ---------------------------------------------------------------------------
// Runner abstraction
// ---------------------------------------------------------------------------

/// Runs the subtitle subprocess operations for one media file.
///
/// Abstracted so the subtitle service can be tested without real ffprobe /
/// ffmpeg on `PATH` — the same injection style as metadata providers,
/// [`crate::probe::ProbeRunner`], and [`crate::transcode::TranscodeRunner`].
/// The default implementation is [`FfmpegSubtitleRunner`].
#[async_trait]
pub trait SubtitleRunner: Send + Sync {
    /// Probe the container's embedded subtitle streams (language, codec,
    /// forced/default dispositions).
    async fn discover_embedded(
        &self,
        input: &Path,
    ) -> Result<Vec<ProbedSubtitleStream>, SubtitleError>;

    /// Extract one embedded subtitle stream to a standalone file in its
    /// native text format. `format` selects the output encoder; the output
    /// extension must match (the service derives it via
    /// [`native_extension`]).
    async fn extract(
        &self,
        input: &Path,
        track_index: i64,
        format: SubtitleFormat,
        output: &Path,
    ) -> Result<(), SubtitleError>;

    /// Extract one embedded subtitle stream directly to WebVTT in a single
    /// ffmpeg pass — no intermediate native file. This halves the first-serve
    /// work versus `extract` + `convert_to_vtt` (each pass reads the source).
    async fn extract_to_vtt(
        &self,
        input: &Path,
        track_index: i64,
        output: &Path,
    ) -> Result<(), SubtitleError>;

    /// Convert a standalone subtitle file (SRT/ASS) to WebVTT.
    async fn convert_to_vtt(&self, input: &Path, output: &Path) -> Result<(), SubtitleError>;
}

/// Default [`SubtitleRunner`]: resolves `ffprobe` and `ffmpeg` from `PATH`.
#[derive(Debug, Clone)]
pub struct FfmpegSubtitleRunner {
    ffprobe: String,
    ffmpeg: String,
}

impl FfmpegSubtitleRunner {
    /// Create a runner using the default `ffprobe`/`ffmpeg` binaries from `PATH`.
    pub fn new() -> Self {
        Self {
            ffprobe: FFPROBE.to_owned(),
            ffmpeg: FFMPEG.to_owned(),
        }
    }

    /// Create a runner using specific executables (for tests with stubs).
    pub fn with_executables(ffprobe: impl Into<String>, ffmpeg: impl Into<String>) -> Self {
        Self {
            ffprobe: ffprobe.into(),
            ffmpeg: ffmpeg.into(),
        }
    }
}

impl Default for FfmpegSubtitleRunner {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl SubtitleRunner for FfmpegSubtitleRunner {
    async fn discover_embedded(
        &self,
        input: &Path,
    ) -> Result<Vec<ProbedSubtitleStream>, SubtitleError> {
        let output = tokio::process::Command::new(&self.ffprobe)
            .args(["-v", "error", "-print_format", "json", "-show_streams"])
            .arg(input)
            .output()
            .await
            .map_err(|e| match e.kind() {
                std::io::ErrorKind::NotFound => {
                    SubtitleError::FfprobeNotFound(self.ffprobe.clone())
                }
                _ => SubtitleError::FfprobeFailed {
                    status: "spawn error".to_string(),
                    stderr: e.to_string(),
                },
            })?;

        if !output.status.success() {
            return Err(SubtitleError::FfprobeFailed {
                status: output.status.to_string(),
                stderr: String::from_utf8_lossy(&output.stderr).trim().to_string(),
            });
        }

        parse_ffprobe_subtitle_streams(&String::from_utf8_lossy(&output.stdout))
    }

    async fn extract(
        &self,
        input: &Path,
        track_index: i64,
        format: SubtitleFormat,
        output: &Path,
    ) -> Result<(), SubtitleError> {
        let encoder = match format {
            SubtitleFormat::Srt => "srt",
            SubtitleFormat::Ass => "ass",
            SubtitleFormat::Vtt => "webvtt",
            SubtitleFormat::Unsupported => {
                return Err(SubtitleError::UnsupportedFormat(format!("{format:?}")))
            }
        };
        // Select by absolute stream index (`-map 0:{n}`), NOT the per-type
        // ordinal (`-map 0:s:{n}`). ffprobe's track_index is the absolute
        // stream index; `0:s:N` counts N among subtitle streams only and
        // would select the wrong stream whenever another stream type
        // precedes the target (verified against ffmpeg 8.0.1).
        let map_arg = format!("0:{track_index}");

        let output = tokio::process::Command::new(&self.ffmpeg)
            .arg("-hide_banner")
            .arg("-loglevel")
            .arg("error")
            .arg("-i")
            .arg(input)
            .arg("-map")
            .arg(&map_arg)
            .arg("-c:s")
            .arg(encoder)
            .arg("-y")
            .arg(output)
            .output()
            .await
            .map_err(|e| match e.kind() {
                std::io::ErrorKind::NotFound => SubtitleError::FfmpegNotFound(self.ffmpeg.clone()),
                _ => SubtitleError::SpawnError(e.to_string()),
            })?;

        if !output.status.success() {
            return Err(SubtitleError::FfmpegFailed {
                status: output.status.to_string(),
                stderr: String::from_utf8_lossy(&output.stderr).trim().to_string(),
            });
        }
        Ok(())
    }

    async fn extract_to_vtt(
        &self,
        input: &Path,
        track_index: i64,
        output: &Path,
    ) -> Result<(), SubtitleError> {
        let map_arg = format!("0:{track_index}");
        let output = tokio::process::Command::new(&self.ffmpeg)
            .arg("-hide_banner")
            .arg("-loglevel")
            .arg("error")
            .arg("-i")
            .arg(input)
            .arg("-map")
            .arg(&map_arg)
            .arg("-c:s")
            .arg("webvtt")
            .arg("-y")
            .arg(output)
            .output()
            .await
            .map_err(|e| match e.kind() {
                std::io::ErrorKind::NotFound => SubtitleError::FfmpegNotFound(self.ffmpeg.clone()),
                _ => SubtitleError::SpawnError(e.to_string()),
            })?;

        if !output.status.success() {
            return Err(SubtitleError::FfmpegFailed {
                status: output.status.to_string(),
                stderr: String::from_utf8_lossy(&output.stderr).trim().to_string(),
            });
        }
        Ok(())
    }

    async fn convert_to_vtt(&self, input: &Path, output: &Path) -> Result<(), SubtitleError> {
        let output = tokio::process::Command::new(&self.ffmpeg)
            .arg("-hide_banner")
            .arg("-loglevel")
            .arg("error")
            .arg("-i")
            .arg(input)
            .arg("-c:s")
            .arg("webvtt")
            .arg("-y")
            .arg(output)
            .output()
            .await
            .map_err(|e| match e.kind() {
                std::io::ErrorKind::NotFound => SubtitleError::FfmpegNotFound(self.ffmpeg.clone()),
                _ => SubtitleError::SpawnError(e.to_string()),
            })?;

        if !output.status.success() {
            return Err(SubtitleError::FfmpegFailed {
                status: output.status.to_string(),
                stderr: String::from_utf8_lossy(&output.stderr).trim().to_string(),
            });
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Discovery result types
// ---------------------------------------------------------------------------

/// A single embedded subtitle stream probed from the container.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ProbedSubtitleStream {
    /// The stream index as reported by ffprobe (unique per file).
    pub track_index: i64,
    /// Raw codec identifier, e.g. "subrip", "ass", "webvtt", "hdmv_pgs_subtitle".
    pub codec: Option<String>,
    /// ISO 639 language tag from the stream's tags, if reported.
    pub language: Option<String>,
    /// The stream's `tags.title`, if reported.
    pub title: Option<String>,
    /// `disposition.forced` — forced tracks are shown even when subs are off.
    pub forced: bool,
    /// `disposition.default` — the player should enable this track by default.
    pub is_default: bool,
    /// `disposition.hearing_impaired` — SDH/CC tracks.
    pub hearing_impaired: bool,
}

/// Normalized subtitle format used to decide extraction/conversion behavior.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubtitleFormat {
    /// SubRip — extracted natively, converted to VTT on demand.
    Srt,
    /// Advanced SubStation Alpha — extracted natively, converted to VTT on
    /// demand (styling is lossy).
    Ass,
    /// WebVTT — extracted natively, served as-is (no conversion).
    Vtt,
    /// Anything else (e.g. `hdmv_pgs_subtitle` bitmap subs) — listed at
    /// discovery but not servable: ffmpeg cannot convert it to WebVTT.
    Unsupported,
}

// ---------------------------------------------------------------------------
// Format helpers
// ---------------------------------------------------------------------------

/// Map an ffprobe subtitle codec name to its normalized format.
pub fn format_from_codec(codec: &str) -> SubtitleFormat {
    match codec.to_lowercase().as_str() {
        // "subrip" is SRT; "mov_text" is the MP4 text codec — both convert
        // to WebVTT via the SRT path.
        "subrip" | "mov_text" => SubtitleFormat::Srt,
        "ass" | "ssa" => SubtitleFormat::Ass,
        "webvtt" => SubtitleFormat::Vtt,
        _ => SubtitleFormat::Unsupported,
    }
}

/// Map a sidecar file extension (without the dot, lowercased) to a format.
pub fn format_from_extension(ext: &str) -> SubtitleFormat {
    match ext.to_lowercase().as_str() {
        "srt" => SubtitleFormat::Srt,
        "ass" | "ssa" => SubtitleFormat::Ass,
        "vtt" => SubtitleFormat::Vtt,
        _ => SubtitleFormat::Unsupported,
    }
}

/// Parse a `subtitles.format` column value back into a format.
///
/// The column stores the normalized names ("srt"/"ass"/"vtt") for known
/// formats and the raw codec for unsupported ones — anything not recognized
/// here is [`SubtitleFormat::Unsupported`].
pub fn format_from_string(s: &str) -> SubtitleFormat {
    match s.to_lowercase().as_str() {
        "srt" | "subrip" => SubtitleFormat::Srt,
        "ass" | "ssa" => SubtitleFormat::Ass,
        "vtt" | "webvtt" => SubtitleFormat::Vtt,
        _ => SubtitleFormat::Unsupported,
    }
}

/// The label stored in the `subtitles.format` column.
///
/// Known formats store their normalized name; unsupported formats store the
/// raw codec (so the list response tells the client what it is).
pub fn format_label(format: SubtitleFormat, raw: Option<&str>) -> String {
    match format {
        SubtitleFormat::Srt => "srt".to_owned(),
        SubtitleFormat::Ass => "ass".to_owned(),
        SubtitleFormat::Vtt => "vtt".to_owned(),
        SubtitleFormat::Unsupported => raw.unwrap_or("unknown").to_owned(),
    }
}

/// The standalone-file extension for an extractable format.
pub fn native_extension(format: SubtitleFormat) -> Option<&'static str> {
    match format {
        SubtitleFormat::Srt => Some("srt"),
        SubtitleFormat::Ass => Some("ass"),
        SubtitleFormat::Vtt => Some("vtt"),
        SubtitleFormat::Unsupported => None,
    }
}

// ---------------------------------------------------------------------------
// Sidecar filename matching (best-effort)
// ---------------------------------------------------------------------------

/// Match a sidecar's file stem against the media file's stem.
///
/// Supported conventions (v1):
/// - `Movie.srt` next to `Movie.mkv` → exact stem match, no language.
/// - `Movie.en.srt` → language suffix after the media stem.
/// - `Movie.en.forced.srt` → language suffix + a trailing `forced` marker.
///
/// The language segment is matched against common ISO 639-1 (two-letter) and
/// ISO 639-2/3 (three-letter) codes, case-insensitively. An unrecognized
/// suffix is **not** an error — the sidecar still matches, but with a
/// `None` language (never guessed at).
/// Anything that does not structurally match the media stem returns `None`
/// (no match — the file is not a sidecar for this media item).
///
/// Returns `(language, forced)` on a match.
pub fn match_sidecar_stem(media_stem: &str, sidecar_stem: &str) -> Option<(Option<String>, bool)> {
    if sidecar_stem == media_stem {
        return Some((None, false));
    }

    // Language-suffix convention: <media_stem>.<lang> or <media_stem>.<lang>.forced.
    let suffix = sidecar_stem.strip_prefix(media_stem)?;
    if !suffix.starts_with('.') {
        return None;
    }
    let segments: Vec<&str> = suffix.trim_start_matches('.').split('.').collect();
    match segments.as_slice() {
        [lang] => Some((language_code(lang), false)),
        [lang, "forced"] => Some((language_code(lang), true)),
        _ => None,
    }
}

/// Best-effort language-code recognition: common two/three-letter ISO codes,
/// case-insensitive, returned lowercased. Unrecognized values yield `None`.
pub fn language_code(s: &str) -> Option<String> {
    let lower = s.to_ascii_lowercase();
    if ISO_639_1.contains(&lower.as_str()) || ISO_639_2_COMMON.contains(&lower.as_str()) {
        Some(lower)
    } else {
        None
    }
}

/// ISO 639-1 alpha-2 codes (the full 184-entry standard set).
const ISO_639_1: &[&str] = &[
    "aa", "ab", "ae", "af", "ak", "am", "an", "ar", "as", "av", "ay", "az", "ba", "be", "bg", "bh",
    "bi", "bm", "bn", "bo", "br", "bs", "ca", "ce", "ch", "co", "cr", "cs", "cu", "cv", "cy", "da",
    "de", "dv", "dz", "ee", "el", "en", "eo", "es", "et", "eu", "fa", "ff", "fi", "fj", "fo", "fr",
    "fy", "ga", "gd", "gl", "gn", "gu", "gv", "ha", "he", "hi", "ho", "hr", "ht", "hu", "hy", "hz",
    "ia", "id", "ie", "ig", "ii", "ik", "io", "is", "it", "iu", "ja", "jv", "ka", "kg", "ki", "kj",
    "kk", "kl", "km", "kn", "ko", "kr", "ks", "ku", "kv", "kw", "ky", "la", "lb", "lg", "li", "ln",
    "lo", "lt", "lu", "lv", "mg", "mh", "mi", "mk", "ml", "mn", "mr", "ms", "mt", "my", "na", "nb",
    "nd", "ne", "ng", "nl", "nn", "no", "nr", "nv", "ny", "oc", "oj", "om", "or", "os", "pa", "pi",
    "pl", "ps", "pt", "qu", "rm", "rn", "ro", "ru", "rw", "sa", "sc", "sd", "se", "sg", "si", "sk",
    "sl", "sm", "sn", "so", "sq", "sr", "ss", "st", "su", "sv", "sw", "ta", "te", "tg", "th", "ti",
    "tk", "tl", "tn", "to", "tr", "ts", "tt", "tw", "ty", "ug", "uk", "ur", "uz", "ve", "vi", "vo",
    "wa", "wo", "xh", "yi", "yo", "za", "zh", "zu",
];

/// Common ISO 639-2/639-3 three-letter codes (curated — the full standard is
/// ~500 entries; these cover the codes commonly seen in sidecar filenames).
/// Both terminology and bibliographic spellings are included where they
/// differ (e.g. `deu`/`ger`) — either is accepted as-is.
const ISO_639_2_COMMON: &[&str] = &[
    "afr", "alb", "amh", "ara", "arm", "baq", "bel", "ben", "bos", "bul", "bur", "cat", "ces",
    "chi", "cze", "dan", "deu", "dut", "ell", "eng", "est", "eus", "fas", "fil", "fin", "fra",
    "fre", "ger", "glg", "gre", "guj", "hau", "heb", "hin", "hrv", "hun", "ice", "igb", "ind",
    "isl", "ita", "jpn", "kan", "khm", "kin", "kor", "lao", "lav", "lit", "mac", "mal", "mar",
    "may", "mkd", "mlt", "mon", "msa", "mya", "nep", "nld", "nor", "pan", "per", "pol", "por",
    "ron", "rum", "rus", "san", "sin", "slo", "slk", "slv", "spa", "sqi", "srp", "swa", "swe",
    "tam", "tel", "tha", "tur", "ukr", "urd", "vie", "wel", "wol", "xho", "yor", "zho", "zul",
];

// ---------------------------------------------------------------------------
// Error type
// ---------------------------------------------------------------------------

/// Errors from the subtitle subprocess layer.
#[derive(Error, Debug, Clone, PartialEq, Eq)]
pub enum SubtitleError {
    /// The ffprobe executable could not be spawned (missing, not on PATH, …).
    #[error("ffprobe executable not found: {0}")]
    FfprobeNotFound(String),

    /// ffprobe ran but exited non-zero — the file is unprobeable.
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

    /// The ffmpeg executable could not be spawned (missing, not on PATH, …).
    #[error("ffmpeg executable not found: {0}")]
    FfmpegNotFound(String),

    /// ffmpeg ran but exited non-zero (unreadable input, missing codec, …).
    #[error("ffmpeg failed (exit {status}): {stderr}")]
    FfmpegFailed {
        /// Exit status description, e.g. "exit status: 1".
        status: String,
        /// ffmpeg's stderr output (may be empty).
        stderr: String,
    },

    /// A subprocess could not be spawned (I/O error unrelated to PATH).
    #[error("failed to spawn subtitle tool: {0}")]
    SpawnError(String),

    /// The format cannot be extracted to a standalone file.
    #[error("unsupported subtitle format for extraction: {0}")]
    UnsupportedFormat(String),
}

// ---------------------------------------------------------------------------
// ffprobe JSON model — only the fields this module consumes
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct FfprobeOutput {
    #[serde(default)]
    streams: Vec<FfprobeStream>,
}

#[derive(Debug, Deserialize)]
struct FfprobeStream {
    index: Option<i64>,
    codec_name: Option<String>,
    codec_type: Option<String>,
    #[serde(default)]
    tags: FfprobeTags,
    #[serde(default)]
    disposition: FfprobeDisposition,
}

#[derive(Debug, Default, Deserialize)]
struct FfprobeTags {
    #[serde(default)]
    language: Option<String>,
    #[serde(default)]
    title: Option<String>,
}

/// Stream dispositions as reported by ffprobe's `-show_streams` output
/// (e.g. `"disposition": { "default": 1, "forced": 0,... }`).
#[derive(Debug, Default, Deserialize)]
struct FfprobeDisposition {
    #[serde(default)]
    forced: Option<i64>,
    #[serde(default, rename = "default")]
    is_default: Option<i64>,
    #[serde(default)]
    hearing_impaired: Option<i64>,
}

/// Parse ffprobe's `-show_streams` JSON output, keeping only subtitle streams.
///
/// Public so tests can exercise the parser directly with fixture output.
pub fn parse_ffprobe_subtitle_streams(
    json: &str,
) -> Result<Vec<ProbedSubtitleStream>, SubtitleError> {
    let output: FfprobeOutput =
        serde_json::from_str(json).map_err(|e| SubtitleError::InvalidJson(e.to_string()))?;

    let mut streams = Vec::new();
    for (ordinal, stream) in output.streams.iter().enumerate() {
        if stream.codec_type.as_deref() != Some("subtitle") {
            continue;
        }
        streams.push(ProbedSubtitleStream {
            track_index: stream.index.unwrap_or(ordinal as i64),
            codec: stream.codec_name.clone(),
            language: stream.tags.language.clone(),
            title: stream.tags.title.clone(),
            forced: stream.disposition.forced.unwrap_or(0) != 0,
            is_default: stream.disposition.is_default.unwrap_or(0) != 0,
            hearing_impaired: stream.disposition.hearing_impaired.unwrap_or(0) != 0,
        });
    }
    Ok(streams)
}

// ---------------------------------------------------------------------------
// Stub runner (test-only)
// ---------------------------------------------------------------------------

/// A [`SubtitleRunner`] that never touches real ffprobe/ffmpeg.
///
/// - `discover_embedded` reports no embedded streams — use
///   [`RecordingSubtitleRunner`] (below) when canned streams are needed.
/// - `extract` writes a minimal valid WebVTT file.
/// - `convert_to_vtt` copies the input bytes unchanged (identity conversion —
///   enough for pipeline tests that assert "the cached file serves the
///   source content").
///
/// Gated behind `test-utils` so production builds never compile it.
#[cfg(any(test, feature = "test-utils"))]
#[derive(Debug, Clone, Default)]
pub struct StubSubtitleRunner;

#[cfg(any(test, feature = "test-utils"))]
#[async_trait]
impl SubtitleRunner for StubSubtitleRunner {
    async fn discover_embedded(
        &self,
        _input: &Path,
    ) -> Result<Vec<ProbedSubtitleStream>, SubtitleError> {
        Ok(Vec::new())
    }

    async fn extract(
        &self,
        _input: &Path,
        _track_index: i64,
        _format: SubtitleFormat,
        output: &Path,
    ) -> Result<(), SubtitleError> {
        std::fs::write(output, b"WEBVTT\n\n").map_err(|e| SubtitleError::SpawnError(e.to_string()))
    }

    async fn extract_to_vtt(
        &self,
        _input: &Path,
        _track_index: i64,
        output: &Path,
    ) -> Result<(), SubtitleError> {
        std::fs::write(output, b"WEBVTT\n\n").map_err(|e| SubtitleError::SpawnError(e.to_string()))
    }

    async fn convert_to_vtt(&self, input: &Path, output: &Path) -> Result<(), SubtitleError> {
        let bytes = std::fs::read(input).map_err(|e| SubtitleError::SpawnError(e.to_string()))?;
        std::fs::write(output, bytes).map_err(|e| SubtitleError::SpawnError(e.to_string()))
    }
}

// ---------------------------------------------------------------------------
// Recording runner (test-only)
// ---------------------------------------------------------------------------

/// A [`SubtitleRunner`] that records per-operation call counts and serves
/// canned embedded streams — the "recording runner" pattern from the
/// transcode service tests, shared across the core and api test suites via
/// the `test-utils` feature.
///
/// - `discover_embedded` returns the configured canned streams and counts
///   calls (an optional delay widens the race window for the concurrent-
///   discovery test).
/// - `extract` writes a plausible native-format file per [`SubtitleFormat`]
///   and counts calls.
/// - `convert_to_vtt` copies the input bytes unchanged (identity conversion)
///   and counts calls.
///
/// Call counters are shared across clones — clone the runner into the
/// service and keep one copy for assertions.
#[cfg(any(test, feature = "test-utils"))]
#[derive(Clone, Default)]
pub struct RecordingSubtitleRunner {
    embedded: Arc<tokio::sync::Mutex<Vec<ProbedSubtitleStream>>>,
    discover_calls: Arc<AtomicUsize>,
    extract_calls: Arc<AtomicUsize>,
    convert_calls: Arc<AtomicUsize>,
    extract_to_vtt_calls: Arc<AtomicUsize>,
    /// Optional pause inside `discover_embedded` — concurrency tests widen
    /// the race window so the per-item discovery lock is genuinely contended.
    discover_delay: Option<std::time::Duration>,
}

#[cfg(any(test, feature = "test-utils"))]
impl RecordingSubtitleRunner {
    /// A runner reporting `streams` from discovery.
    pub fn with_embedded(streams: Vec<ProbedSubtitleStream>) -> Self {
        Self {
            embedded: Arc::new(tokio::sync::Mutex::new(streams)),
            ..Default::default()
        }
    }

    /// A runner reporting `streams` after pausing `delay` inside discovery.
    pub fn with_delayed_discovery(
        streams: Vec<ProbedSubtitleStream>,
        delay: std::time::Duration,
    ) -> Self {
        Self {
            embedded: Arc::new(tokio::sync::Mutex::new(streams)),
            discover_delay: Some(delay),
            ..Default::default()
        }
    }

    /// How many times `discover_embedded` has been called.
    pub fn discover_calls(&self) -> usize {
        self.discover_calls
            .load(std::sync::atomic::Ordering::SeqCst)
    }

    /// How many times `extract` has been called.
    pub fn extract_calls(&self) -> usize {
        self.extract_calls.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// How many times `extract_to_vtt` has been called.
    pub fn extract_to_vtt_calls(&self) -> usize {
        self.extract_to_vtt_calls
            .load(std::sync::atomic::Ordering::SeqCst)
    }

    /// How many times `convert_to_vtt` has been called.
    pub fn convert_calls(&self) -> usize {
        self.convert_calls.load(std::sync::atomic::Ordering::SeqCst)
    }
}

#[cfg(any(test, feature = "test-utils"))]
#[async_trait]
impl SubtitleRunner for RecordingSubtitleRunner {
    async fn discover_embedded(
        &self,
        _input: &Path,
    ) -> Result<Vec<ProbedSubtitleStream>, SubtitleError> {
        self.discover_calls
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if let Some(delay) = self.discover_delay {
            tokio::time::sleep(delay).await;
        }
        let streams = self.embedded.lock().await.clone();
        Ok(streams)
    }

    async fn extract(
        &self,
        _input: &Path,
        _track_index: i64,
        format: SubtitleFormat,
        output: &Path,
    ) -> Result<(), SubtitleError> {
        self.extract_calls
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let contents = match format {
            SubtitleFormat::Srt => "1\n00:00:01,000 --> 00:00:03,000\nHello world\n\n",
            SubtitleFormat::Ass => "[Script Info]\nScriptType: v4.00+\n",
            SubtitleFormat::Vtt => "WEBVTT\n\n00:01.000 --> 00:03.000\nHello world\n",
            SubtitleFormat::Unsupported => "unsupported",
        };
        std::fs::write(output, contents).map_err(|e| SubtitleError::SpawnError(e.to_string()))
    }

    async fn extract_to_vtt(
        &self,
        _input: &Path,
        _track_index: i64,
        output: &Path,
    ) -> Result<(), SubtitleError> {
        self.extract_to_vtt_calls
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        std::fs::write(output, "WEBVTT\n\n00:01.000 --> 00:03.000\nHello world\n")
            .map_err(|e| SubtitleError::SpawnError(e.to_string()))
    }

    async fn convert_to_vtt(&self, input: &Path, output: &Path) -> Result<(), SubtitleError> {
        self.convert_calls
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let bytes = std::fs::read(input).map_err(|e| SubtitleError::SpawnError(e.to_string()))?;
        std::fs::write(output, bytes).map_err(|e| SubtitleError::SpawnError(e.to_string()))
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    // ── ffprobe JSON parsing ────────────────────────────────────────────

    const SUBTITLE_FIXTURE_JSON: &str = r#"{
      "streams": [
        {"index": 0, "codec_name": "h264", "codec_type": "video"},
        {"index": 1, "codec_name": "subrip", "codec_type": "subtitle",
         "tags": {"language": "eng"},
         "disposition": {"default": 1, "forced": 0}},
        {"index": 2, "codec_name": "ass", "codec_type": "subtitle",
         "tags": {"language": "fra"},
         "disposition": {"default": 0, "forced": 1}},
        {"index": 3, "codec_name": "bin_data", "codec_type": "data"}
      ]
    }"#;

    #[test]
    fn parse_ffprobe_subtitle_streams_extracts_language_flags_and_dispositions() {
        let streams = parse_ffprobe_subtitle_streams(SUBTITLE_FIXTURE_JSON).expect("parse fixture");

        assert_eq!(streams.len(), 2, "video and data streams must be skipped");
        assert_eq!(streams[0].track_index, 1);
        assert_eq!(streams[0].codec.as_deref(), Some("subrip"));
        assert_eq!(streams[0].language.as_deref(), Some("eng"));
        assert!(
            streams[0].is_default,
            "disposition.default=1 must map to is_default"
        );
        assert!(!streams[0].forced);
        assert_eq!(streams[1].track_index, 2);
        assert_eq!(streams[1].codec.as_deref(), Some("ass"));
        assert_eq!(streams[1].language.as_deref(), Some("fra"));
        assert!(streams[1].forced, "disposition.forced=1 must map to forced");
        assert!(!streams[1].is_default);
    }

    #[test]
    fn parse_ffprobe_subtitle_streams_missing_dispositions_yield_false_flags() {
        // A subtitle stream with no disposition object at all (older files).
        let json = r#"{"streams": [{"index": 0, "codec_name": "webvtt", "codec_type": "subtitle", "tags": {"language": "eng"}}]}"#;
        let streams = parse_ffprobe_subtitle_streams(json).expect("parse fixture");
        assert_eq!(streams.len(), 1);
        assert!(!streams[0].forced);
        assert!(!streams[0].is_default);
        assert_eq!(streams[0].language.as_deref(), Some("eng"));
    }

    #[test]
    fn parse_ffprobe_subtitle_streams_no_subtitles_yields_empty() {
        let json = r#"{"streams": [{"index": 0, "codec_name": "h264", "codec_type": "video"}]}"#;
        let streams = parse_ffprobe_subtitle_streams(json).expect("parse fixture");
        assert!(streams.is_empty());
    }

    #[test]
    fn parse_ffprobe_subtitle_streams_invalid_json_returns_named_error() {
        let err = parse_ffprobe_subtitle_streams("not json").expect_err("must fail");
        assert!(matches!(err, SubtitleError::InvalidJson(_)));
    }

    // ── Format mapping ───────────────────────────────────────────────────

    #[test]
    fn format_from_codec_maps_known_codecs() {
        assert_eq!(format_from_codec("subrip"), SubtitleFormat::Srt);
        assert_eq!(format_from_codec("mov_text"), SubtitleFormat::Srt);
        assert_eq!(format_from_codec("ass"), SubtitleFormat::Ass);
        assert_eq!(format_from_codec("ssa"), SubtitleFormat::Ass);
        assert_eq!(format_from_codec("webvtt"), SubtitleFormat::Vtt);
        assert_eq!(
            format_from_codec("hdmv_pgs_subtitle"),
            SubtitleFormat::Unsupported
        );
        // Case-insensitive.
        assert_eq!(format_from_codec("SUBRIP"), SubtitleFormat::Srt);
    }

    #[test]
    fn format_from_extension_maps_known_extensions() {
        assert_eq!(format_from_extension("srt"), SubtitleFormat::Srt);
        assert_eq!(format_from_extension("ass"), SubtitleFormat::Ass);
        assert_eq!(format_from_extension("vtt"), SubtitleFormat::Vtt);
        assert_eq!(format_from_extension("sup"), SubtitleFormat::Unsupported);
    }

    #[test]
    fn format_label_round_trips_normalized_names() {
        assert_eq!(format_label(SubtitleFormat::Srt, None), "srt");
        assert_eq!(format_label(SubtitleFormat::Ass, None), "ass");
        assert_eq!(format_label(SubtitleFormat::Vtt, None), "vtt");
        assert_eq!(
            format_label(SubtitleFormat::Unsupported, Some("hdmv_pgs_subtitle")),
            "hdmv_pgs_subtitle"
        );
        assert_eq!(format_label(SubtitleFormat::Unsupported, None), "unknown");
    }

    #[test]
    fn format_from_string_parses_stored_labels() {
        assert_eq!(format_from_string("srt"), SubtitleFormat::Srt);
        assert_eq!(format_from_string("ass"), SubtitleFormat::Ass);
        assert_eq!(format_from_string("vtt"), SubtitleFormat::Vtt);
        assert_eq!(
            format_from_string("hdmv_pgs_subtitle"),
            SubtitleFormat::Unsupported
        );
    }

    #[test]
    fn native_extension_matches_formats() {
        assert_eq!(native_extension(SubtitleFormat::Srt), Some("srt"));
        assert_eq!(native_extension(SubtitleFormat::Ass), Some("ass"));
        assert_eq!(native_extension(SubtitleFormat::Vtt), Some("vtt"));
        assert_eq!(native_extension(SubtitleFormat::Unsupported), None);
    }

    // ── Sidecar stem matching ────────────────────────────────────────────

    #[test]
    fn sidecar_exact_stem_matches_without_language() {
        assert_eq!(
            match_sidecar_stem("Movie.Name.2010", "Movie.Name.2010"),
            Some((None, false))
        );
    }

    #[test]
    fn sidecar_two_letter_language_suffix_matches() {
        assert_eq!(
            match_sidecar_stem("Movie", "Movie.en"),
            Some((Some("en".to_owned()), false))
        );
    }

    #[test]
    fn sidecar_three_letter_language_suffix_matches() {
        assert_eq!(
            match_sidecar_stem("Movie", "Movie.eng"),
            Some((Some("eng".to_owned()), false))
        );
    }

    #[test]
    fn sidecar_forced_suffix_matches_with_forced_flag() {
        assert_eq!(
            match_sidecar_stem("Movie", "Movie.en.forced"),
            Some((Some("en".to_owned()), true))
        );
    }

    #[test]
    fn sidecar_uppercase_language_is_lowercased() {
        assert_eq!(
            match_sidecar_stem("Movie", "Movie.EN"),
            Some((Some("en".to_owned()), false))
        );
    }

    #[test]
    fn sidecar_unrecognized_suffix_matches_with_unknown_language() {
        // Unknown suffix — still a structural match, language stored as null
        // rather than guessed.
        assert_eq!(
            match_sidecar_stem("Movie", "Movie.xyz"),
            Some((None, false))
        );
        assert_eq!(
            match_sidecar_stem("Movie", "Movie.xyz.forced"),
            Some((None, true))
        );
    }

    #[test]
    fn sidecar_unrelated_stem_does_not_match() {
        assert_eq!(match_sidecar_stem("Movie", "Other"), None);
        // A suffix with more than one unknown segment is not a match.
        assert_eq!(match_sidecar_stem("Movie", "Movie.a.b"), None);
        // Media stem mismatch with a plausible-looking suffix.
        assert_eq!(match_sidecar_stem("Movie.Name.2010", "Other.en"), None);
    }

    #[test]
    fn sidecar_multi_segment_media_stem_suffix_matches() {
        // Media stem with dots in the title: Movie.Name.2010 + Movie.Name.2010.en
        assert_eq!(
            match_sidecar_stem("Movie.Name.2010", "Movie.Name.2010.en"),
            Some((Some("en".to_owned()), false))
        );
    }

    #[test]
    fn language_code_recognizes_common_codes() {
        for code in [
            "en", "fr", "de", "es", "ja", "zh", "eng", "fra", "ger", "deu", "ita", "spa",
        ] {
            assert_eq!(
                language_code(code).as_deref(),
                Some(code),
                "{code} must be recognized"
            );
        }
        // Case-insensitive, lowercased output.
        assert_eq!(language_code("EN").as_deref(), Some("en"));
    }

    #[test]
    fn language_code_rejects_unrecognized_values() {
        for code in ["xyz", "123", "xx", "longcode"] {
            assert_eq!(language_code(code), None, "{code} must not be recognized");
        }
    }

    // ── Real-binary integration (ffprobe/ffmpeg on PATH) ─────────────────
    //
    // These tests exercise the actual subprocess commands against real
    // binaries. ffprobe and ffmpeg are required host dependencies, so they
    // are present in production; when a binary is absent (e.g. bare CI) the
    // tests pass without asserting rather than fail spuriously.

    async fn ffmpeg_available() -> bool {
        tokio::process::Command::new(FFMPEG)
            .arg("-version")
            .output()
            .await
            .map(|o| o.status.success())
            .unwrap_or(false)
    }

    async fn ffprobe_available() -> bool {
        tokio::process::Command::new(FFPROBE)
            .arg("-version")
            .output()
            .await
            .map(|o| o.status.success())
            .unwrap_or(false)
    }

    /// Build a tiny mkv with two embedded subtitle streams (eng default SRT,
    /// fra forced ASS) using real ffmpeg. Returns None when ffmpeg is absent.
    async fn build_fixture_mkv(dir: &Path) -> Option<PathBuf> {
        if !ffmpeg_available().await {
            return None;
        }
        let srt = dir.join("in.srt");
        std::fs::write(&srt, "1\n00:00:01,000 --> 00:00:03,000\nHello world\n\n")
            .expect("write srt");
        let ass = dir.join("in.ass");
        std::fs::write(
            &ass,
            "[Script Info]\nScriptType: v4.00+\n\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour\nStyle: Default,Arial,20,&H00FFFFFF\n\n[Events]\nFormat: Layer, Start, End, Style, Text\nDialogue: 0,0:00:01.00,0:00:03.00,Default,,0,0,0,,Ass text\n",
        )
        .expect("write ass");

        let out = dir.join("fixture.mkv");
        let status = tokio::process::Command::new(FFMPEG)
            .arg("-hide_banner")
            .arg("-loglevel")
            .arg("error")
            .arg("-f")
            .arg("lavfi")
            .arg("-i")
            .arg("color=c=black:s=320x240:d=5")
            .arg("-i")
            .arg(&srt)
            .arg("-i")
            .arg(&ass)
            .arg("-map")
            .arg("0:v")
            .arg("-map")
            .arg("1")
            .arg("-map")
            .arg("2")
            .arg("-c:v")
            .arg("libx264")
            .arg("-preset")
            .arg("ultrafast")
            .arg("-c:s")
            .arg("srt")
            .arg("-metadata:s:s:0")
            .arg("language=eng")
            .arg("-disposition:s:0")
            .arg("default")
            .arg("-metadata:s:s:1")
            .arg("language=fra")
            .arg("-disposition:s:1")
            .arg("forced")
            .arg("-y")
            .arg(&out)
            .status()
            .await
            .expect("spawn ffmpeg");
        if !status.success() {
            panic!("fixture mkv build failed");
        }
        Some(out)
    }

    #[tokio::test]
    async fn discover_embedded_with_real_ffprobe_enumerates_streams_with_flags() {
        if !ffprobe_available().await {
            return;
        }
        let tmp = tempfile::tempdir().expect("tempdir");
        let Some(mkv) = build_fixture_mkv(tmp.path()).await else {
            return;
        };

        let runner = FfmpegSubtitleRunner::new();
        let streams = runner
            .discover_embedded(&mkv)
            .await
            .expect("discovery must succeed");

        assert_eq!(streams.len(), 2);
        assert_eq!(streams[0].track_index, 1);
        assert_eq!(streams[0].codec.as_deref(), Some("subrip"));
        assert_eq!(streams[0].language.as_deref(), Some("eng"));
        assert!(streams[0].is_default);
        assert!(!streams[0].forced);
        assert_eq!(streams[1].track_index, 2);
        assert_eq!(streams[1].language.as_deref(), Some("fra"));
        assert!(streams[1].forced);
    }

    #[tokio::test]
    async fn extract_embedded_with_real_ffmpeg_writes_native_format() {
        if !ffmpeg_available().await {
            return;
        }
        let tmp = tempfile::tempdir().expect("tempdir");
        let Some(mkv) = build_fixture_mkv(tmp.path()).await else {
            return;
        };

        let runner = FfmpegSubtitleRunner::new();
        let out = tmp.path().join("extracted.srt");
        runner
            .extract(&mkv, 1, SubtitleFormat::Srt, &out)
            .await
            .expect("extraction must succeed");

        let contents = std::fs::read_to_string(&out).expect("read extracted file");
        assert!(
            contents.contains("Hello world"),
            "extracted SRT must contain the cue text"
        );
    }

    #[tokio::test]
    async fn convert_srt_with_real_ffmpeg_produces_valid_webvtt() {
        if !ffmpeg_available().await {
            return;
        }
        let tmp = tempfile::tempdir().expect("tempdir");
        let srt = tmp.path().join("in.srt");
        std::fs::write(&srt, "1\n00:00:01,000 --> 00:00:03,000\nHello world\n\n")
            .expect("write srt");

        let runner = FfmpegSubtitleRunner::new();
        let out = tmp.path().join("converted.vtt");
        runner
            .convert_to_vtt(&srt, &out)
            .await
            .expect("conversion must succeed");

        let contents = std::fs::read_to_string(&out).expect("read converted file");
        assert!(
            contents.starts_with("WEBVTT"),
            "converted output must be valid WebVTT: {contents:?}"
        );
        assert!(
            contents.contains("Hello world"),
            "converted output must keep the cue text"
        );
    }

    #[tokio::test]
    async fn convert_ass_with_styling_with_real_ffmpeg_succeeds() {
        if !ffmpeg_available().await {
            return;
        }
        let tmp = tempfile::tempdir().expect("tempdir");
        // An ASS source with styling tags — content correctness is what is
        // asserted, not styling fidelity (a documented limitation).
        let ass = tmp.path().join("in.ass");
        std::fs::write(
            &ass,
            "[Script Info]\nScriptType: v4.00+\n\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour\nStyle: Default,Arial,20,&H00FFFFFF\n\n[Events]\nFormat: Layer, Start, End, Style, Text\nDialogue: 0,0:00:01.00,0:00:03.00,Default,,0,0,0,,{\\fs20}{\\an0}Styled text\n",
        )
        .expect("write styled ass");

        let runner = FfmpegSubtitleRunner::new();
        let out = tmp.path().join("converted.vtt");
        runner
            .convert_to_vtt(&ass, &out)
            .await
            .expect("conversion must not error");

        let contents = std::fs::read_to_string(&out).expect("read converted file");
        assert!(
            contents.starts_with("WEBVTT"),
            "converted output must be valid WebVTT: {contents:?}"
        );
        assert!(
            contents.contains("Styled text"),
            "cue text must survive the conversion"
        );
    }

    #[tokio::test]
    async fn extract_with_real_ffmpeg_errors_on_unprobeable_input() {
        if !ffmpeg_available().await {
            return;
        }
        let tmp = tempfile::tempdir().expect("tempdir");
        let missing = tmp.path().join("does_not_exist.mkv");
        let out = tmp.path().join("out.srt");
        let runner = FfmpegSubtitleRunner::new();
        let err = runner
            .extract(&missing, 0, SubtitleFormat::Srt, &out)
            .await
            .expect_err("extraction must fail");
        assert!(matches!(err, SubtitleError::FfmpegFailed { .. }));
    }
}
