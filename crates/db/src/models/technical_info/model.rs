//! Probed technical/stream metadata: one summary row per media item and one row
//! per probed audio stream, both populated by the probe write path. Subtitle
//! streams live in the unified `subtitles` table.

use crate::{ItemId, MediaAudioTrackId, MediaTechnicalInfoId};

/// The summary technical row for a media item, 1:1 with `media_items`. Container,
/// codec and resolution are all nullable: music has no video, video may have no
/// audio, and ffprobe legitimately omits fields for unusual files.
#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
pub struct MediaTechnicalInfo {
    pub id: MediaTechnicalInfoId,
    pub media_item_id: ItemId,
    /// ffprobe's `format.format_name`.
    pub container: Option<String>,
    /// Codec of the primary (first) video stream, e.g. "h264".
    pub video_codec: Option<String>,
    /// Profile of the primary video stream, e.g. "High", "Main 10" (10-bit).
    pub video_profile: Option<String>,
    /// Pixel format of the primary video stream, e.g. "yuv420p".
    pub video_pix_fmt: Option<String>,
    /// HDR transfer characteristic ("smpte2084"/"arib-std-b67" = HDR), when reported.
    pub color_transfer: Option<String>,
    pub color_primaries: Option<String>,
    /// Color matrix, e.g. "bt2020nc" / "bt709".
    pub color_space: Option<String>,
    /// Color range, e.g. "tv" / "pc".
    pub color_range: Option<String>,
    /// Mastering-display side data as a JSON object string.
    pub mastering_display: Option<String>,
    /// HDR10 max content light level (nits).
    pub max_content_light_level: Option<i64>,
    /// HDR10 max frame-average light level (nits).
    pub max_frame_average_light_level: Option<i64>,
    /// Dolby Vision profile (`DOVI configuration record`), when reported.
    pub dolby_vision_profile: Option<i64>,
    /// Dolby Vision level, when reported.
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
    /// Total duration in seconds, fractional.
    pub duration_seconds: Option<f64>,
    pub created_at: i64,
    pub updated_at: i64,
}

impl MediaTechnicalInfo {
    /// Whether the probed source is HDR (PQ/HLG transfer or Dolby Vision metadata).
    pub fn is_hdr(&self) -> bool {
        mariner_types::is_hdr_transfer(self.color_transfer.as_deref())
            || self.dolby_vision_profile.is_some()
    }

    /// Whether the probed source is higher than 8-bit (including HDR sources).
    pub fn is_high_bit_depth(&self) -> bool {
        mariner_types::is_high_bit_depth_pix_fmt(self.video_pix_fmt.as_deref()) || self.is_hdr()
    }
}

/// One probed audio stream for a media item.
#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
pub struct MediaAudioTrack {
    pub id: MediaAudioTrackId,
    pub media_item_id: ItemId,
    /// ffprobe stream index (unique per file).
    pub track_index: i64,
    /// Codec identifier, e.g. "aac"; `None` when ffprobe omitted `codec_name`.
    pub codec: Option<String>,
    /// ISO 639 language tag from the stream's tags, if reported.
    pub language: Option<String>,
    pub channels: Option<i64>,
    pub title: Option<String>,
    pub is_default: bool,
    pub commentary: bool,
    pub visual_impaired: bool,
    pub created_at: i64,
}

// Subtitle tracks live in the unified `subtitles` table, not the probe tables.
