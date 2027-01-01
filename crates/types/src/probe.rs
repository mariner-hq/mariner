//! Technical-probe interchange types (the shape ffprobe results are stored in).

use crate::MarkerKind;

/// Version of the probe rules, stored with every verdict. Bump it when the
/// rules change so a failed item gets a fresh attempt budget.
pub const PROBE_VERSION: i64 = 3;

/// Classify a chapter title as intro or credits by explicit phrase match only —
/// never substring semantics and never position-based inference. `None` (a plain
/// chapter) for non-matching titles and for chapters without an `end_time`, which
/// offer no skip target.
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

/// Lowercase and collapse non-alphanumeric runs to single spaces, so "Opening
/// Credits" and "opening.credits" both normalize to "opening credits".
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

/// Probed technical data for one media file, stored across the technical-info,
/// audio-track and embedded-subtitle tables.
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
    /// ("smpte2084"/"arib-std-b67" mean HDR).
    pub color_transfer: Option<String>,
    pub color_primaries: Option<String>,
    /// Color matrix, e.g. "bt2020nc" / "bt709". Missing on some files.
    pub color_space: Option<String>,
    /// Color range, e.g. "tv" / "pc".
    pub color_range: Option<String>,
    /// Mastering-display metadata from ffprobe side data, as a JSON object
    /// string (the exact ffprobe fields); `None` when absent.
    pub mastering_display: Option<String>,
    /// HDR10 content-light-level max (nits) from ffprobe side data.
    pub max_content_light_level: Option<i64>,
    /// HDR10 content-light-level average (nits) from ffprobe side data.
    pub max_frame_average_light_level: Option<i64>,
    /// Dolby Vision profile from ffprobe side data (`DOVI configuration record`).
    pub dolby_vision_profile: Option<i64>,
    /// Dolby Vision level from ffprobe side data.
    pub dolby_vision_level: Option<i64>,
    /// Codec of the primary (first) audio stream, e.g. "aac".
    pub audio_codec: Option<String>,
    /// Channel count of the primary audio stream, e.g. 6 for 5.1.
    pub audio_channels: Option<i64>,
    /// Sample rate (Hz) of the primary audio stream, e.g. 48000.
    pub audio_sample_rate: Option<i64>,
    pub resolution_width: Option<i64>,
    pub resolution_height: Option<i64>,
    /// Average frame rate of the primary video stream, e.g. 23.976.
    pub video_frame_rate: Option<f64>,
    /// Total duration in seconds, fractional (from `format.duration`).
    pub duration_seconds: Option<f64>,
    /// Every audio stream in the file, in stream order.
    pub audio_tracks: Vec<ProbedAudioTrack>,
    /// Every subtitle stream in the file, in stream order.
    pub subtitle_tracks: Vec<ProbedSubtitleTrack>,
    /// Every embedded chapter, in chapter order (ffprobe `-show_chapters`); empty
    /// when the container has none.
    pub chapters: Vec<ProbedChapter>,
}

impl Default for ProbedTechnicalInfo {
    /// An empty probe — the base most fixtures start from with
    /// `..ProbedTechnicalInfo::default()`.
    fn default() -> Self {
        ProbedTechnicalInfo {
            container: None,
            video_codec: None,
            video_profile: None,
            video_pix_fmt: None,
            color_transfer: None,
            color_primaries: None,
            color_space: None,
            color_range: None,
            mastering_display: None,
            max_content_light_level: None,
            max_frame_average_light_level: None,
            dolby_vision_profile: None,
            dolby_vision_level: None,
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
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ProbedAudioTrack {
    /// The stream index as reported by ffprobe (unique per file).
    pub track_index: i64,
    pub codec: Option<String>,
    pub language: Option<String>,
    pub channels: Option<i64>,
    pub title: Option<String>,
    pub is_default: bool,
    pub commentary: bool,
    pub visual_impaired: bool,
}

/// A single subtitle stream probed from the file.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ProbedSubtitleTrack {
    /// The stream index as reported by ffprobe (unique per file).
    pub track_index: i64,
    pub codec: Option<String>,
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
/// Chapter timestamps are absolute content times. A point-like chapter without
/// `end_time` can never become an intro/credits skip marker: there is no
/// skip target.
#[derive(Debug, Clone, PartialEq)]
pub struct ProbedChapter {
    /// Absolute start time in seconds (from `start_time`).
    pub start_seconds: f64,
    /// Absolute end time in seconds (from `end_time`), when ffprobe reported one.
    pub end_seconds: Option<f64>,
    pub title: Option<String>,
}

/// True when the pixel format carries more than 8 bits per component (10/12-bit
/// planar, P010/P016, etc.). Used for HDR/high-bit-depth output decisions.
pub fn is_high_bit_depth_pix_fmt(pix_fmt: Option<&str>) -> bool {
    let Some(fmt) = pix_fmt else { return false };
    let fmt = fmt.to_ascii_lowercase();
    fmt.contains("10le")
        || fmt.contains("10be")
        || fmt.contains("12le")
        || fmt.contains("12be")
        || fmt.contains("16le")
        || fmt.contains("16be")
        || fmt.starts_with("p01")
        || fmt.starts_with("p21")
}

/// True for the two HDR transfer characteristics ffprobe reports: PQ
/// (`smpte2084`) and HLG (`arib-std-b67`, sometimes `arib_std_b67`).
pub fn is_hdr_transfer(transfer: Option<&str>) -> bool {
    matches!(
        transfer.map(|s| s.to_ascii_lowercase()).as_deref(),
        Some("smpte2084" | "arib-std-b67" | "arib_std_b67")
    )
}

/// True when the transfer is PQ (HDR10 / Dolby Vision base layer).
pub fn is_pq_transfer(transfer: Option<&str>) -> bool {
    matches!(
        transfer.map(|s| s.to_ascii_lowercase()).as_deref(),
        Some("smpte2084")
    )
}

/// True when the transfer is HLG.
pub fn is_hlg_transfer(transfer: Option<&str>) -> bool {
    matches!(
        transfer.map(|s| s.to_ascii_lowercase()).as_deref(),
        Some("arib-std-b67" | "arib_std_b67")
    )
}
