//! Technical-probe interchange types (the shape ffprobe results are stored in).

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
