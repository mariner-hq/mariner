//! Probed technical/stream metadata data model.
//!
//! `media_technical_info` holds one summary row per media item (1:1);
//! `media_audio_tracks` and `media_subtitle_tracks` hold one row per probed
//! stream. All three tables are populated by the enrichment pipeline via
//! `repo::store_probe_result` — never inline during scanning.

use crate::domain::{ItemId, MediaAudioTrackId, MediaSubtitleTrackId, MediaTechnicalInfoId};

/// The summary technical row for a media item — 1:1 with `media_items`.
///
/// Container, codec and resolution fields are all nullable: a music file has
/// no video stream, a video may have no audio stream, and ffprobe can
/// legitimately omit fields for unusual files.
#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
pub struct MediaTechnicalInfo {
    pub id: MediaTechnicalInfoId,
    pub media_item_id: ItemId,
    /// Container format as reported by ffprobe's `format.format_name`.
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
    /// Total duration in seconds, fractional.
    pub duration_seconds: Option<f64>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// One probed audio stream for a media item.
#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
pub struct MediaAudioTrack {
    pub id: MediaAudioTrackId,
    pub media_item_id: ItemId,
    /// The stream index as reported by ffprobe (unique per file).
    pub track_index: i64,
    /// Codec identifier, e.g. "aac", "ac3", "flac".
    /// `None` when ffprobe omitted `codec_name` for this stream (rare).
    pub codec: Option<String>,
    /// ISO 639 language tag from the stream's tags, if reported.
    pub language: Option<String>,
    /// Channel count, if reported.
    pub channels: Option<i64>,
    pub created_at: i64,
}

/// One probed subtitle stream for a media item.
#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
pub struct MediaSubtitleTrack {
    pub id: MediaSubtitleTrackId,
    pub media_item_id: ItemId,
    /// The stream index as reported by ffprobe (unique per file).
    pub track_index: i64,
    /// Codec identifier, e.g. "subrip", "ass".
    /// `None` when ffprobe omitted `codec_name` for this stream (rare).
    pub codec: Option<String>,
    /// ISO 639 language tag from the stream's tags, if reported.
    pub language: Option<String>,
    pub created_at: i64,
}
