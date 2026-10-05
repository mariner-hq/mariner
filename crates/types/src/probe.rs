//! Technical-probe interchange types (the shape ffprobe results are stored in).

use crate::MarkerKind;

/// Classify a chapter title as intro / credits per the D-3 phrase table.
///
/// Pure and shared by the media probe and the db write path, so it lives with
/// the type it classifies. Explicit phrase matching only — never substring
/// semantics, and never position-based inference. `None` (a plain chapter)
/// for non-matching titles and for chapters without an `end_time` (no skip
/// target).
pub fn classify_chapter(chapter: &ProbedChapter) -> Option<MarkerKind> {
    let title = chapter.title.as_deref()?;
    chapter.end_seconds?;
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
    } else if CREDITS_PHRASES.iter().any(|p| contains(p)) || is_exact("end") || is_exact("closing")
    {
        Some(MarkerKind::Credits)
    } else {
        None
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

/// Probed technical data for one media file — the data stored across
/// `media_technical_info`, `media_audio_tracks` and the `subtitles` table
/// (embedded rows).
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
    /// Average frame rate of the primary video stream, e.g. 23.976.
    pub video_frame_rate: Option<f64>,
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
    /// and tests start from via `..ProbedTechnicalInfo::default`.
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
            video_frame_rate: None,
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
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ProbedSubtitleTrack {
    /// The stream index as reported by ffprobe (unique per file).
    pub track_index: i64,
    /// Codec identifier, e.g. "subrip", "ass", "hdmv_pgs_subtitle".
    pub codec: Option<String>,
    /// ISO 639 language tag from the stream's tags, if reported.
    pub language: Option<String>,
    /// The stream's `tags.title`, if reported (e.g. "English (SDH)").
    pub title: Option<String>,
    /// `disposition.forced` — forced tracks are shown even when subtitles are off.
    pub forced: bool,
    /// `disposition.default` — the player should enable this track by default.
    pub is_default: bool,
    /// `disposition.hearing_impaired` — SDH/CC tracks.
    pub hearing_impaired: bool,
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
