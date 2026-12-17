//! Subtitle format enum and pure format helpers, shared by the probe/write path
//! and the ffmpeg layer so they live in the interchange tier.

/// Normalized subtitle format.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubtitleFormat {
    /// SubRip (and `mov_text`) — convertible to WebVTT.
    Srt,
    /// Advanced SubStation Alpha (`ass`/`ssa`) — convertible to WebVTT, lossily.
    Ass,
    /// WebVTT — servable as-is.
    Vtt,
    /// Bitmap subtitles (PGS / DVD) — not convertible to WebVTT, but burnable
    /// into a transcoded video stream.
    Bitmap,
    /// Anything else — listed but neither servable as WebVTT nor burnable.
    Unsupported,
}

impl SubtitleFormat {
    /// Whether this is a bitmap subtitle format that can be burned into video.
    pub fn is_bitmap(self) -> bool {
        self == SubtitleFormat::Bitmap
    }
}

/// Return the ffprobe stream index for an embedded burnable bitmap subtitle
/// track (PGS or DVD), or `None` for text/external/unknown tracks and for
/// malformed bitmap rows without an index.
pub fn burnable_bitmap_stream_index(
    source: &str,
    format: &str,
    track_index: Option<i64>,
) -> Option<i64> {
    if source.eq_ignore_ascii_case("embedded") && format_from_string(format).is_bitmap() {
        track_index
    } else {
        None
    }
}

/// Whether a subtitle row is an embedded PGS/DVD bitmap track with an ffprobe
/// stream index, i.e. eligible for server-side burn-in.
pub fn is_burnable_bitmap(source: &str, format: &str, track_index: Option<i64>) -> bool {
    burnable_bitmap_stream_index(source, format, track_index).is_some()
}

/// Map an ffprobe subtitle codec name to its normalized format.
pub fn format_from_codec(codec: &str) -> SubtitleFormat {
    match codec.to_lowercase().as_str() {
        // "subrip" is SRT and "mov_text" is the MP4 text codec; both convert via
        // the SRT path.
        "subrip" | "mov_text" => SubtitleFormat::Srt,
        "ass" | "ssa" => SubtitleFormat::Ass,
        "webvtt" => SubtitleFormat::Vtt,
        // Bitmap codecs (ffprobe names): HDMV PGS and DVD subtitles.
        "hdmv_pgs_subtitle" | "dvd_subtitle" => SubtitleFormat::Bitmap,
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

/// Parse a `subtitles.format` value: known formats store normalized names and
/// bitmap/unsupported ones the raw codec. Anything unrecognized maps to
/// [`SubtitleFormat::Unsupported`].
pub fn format_from_string(s: &str) -> SubtitleFormat {
    match s.to_lowercase().as_str() {
        "srt" | "subrip" => SubtitleFormat::Srt,
        "ass" | "ssa" => SubtitleFormat::Ass,
        "vtt" | "webvtt" => SubtitleFormat::Vtt,
        "hdmv_pgs_subtitle" | "dvd_subtitle" => SubtitleFormat::Bitmap,
        _ => SubtitleFormat::Unsupported,
    }
}

/// The label stored in `subtitles.format`: text formats use their normalized
/// name, bitmap/unsupported ones the raw codec so clients can see what it is.
pub fn format_label(format: SubtitleFormat, raw: Option<&str>) -> String {
    match format {
        SubtitleFormat::Srt => "srt".to_owned(),
        SubtitleFormat::Ass => "ass".to_owned(),
        SubtitleFormat::Vtt => "vtt".to_owned(),
        SubtitleFormat::Bitmap | SubtitleFormat::Unsupported => raw.unwrap_or("unknown").to_owned(),
    }
}

/// The standalone-file extension for an extractable format.
pub fn native_extension(format: SubtitleFormat) -> Option<&'static str> {
    match format {
        SubtitleFormat::Srt => Some("srt"),
        SubtitleFormat::Ass => Some("ass"),
        SubtitleFormat::Vtt => Some("vtt"),
        SubtitleFormat::Bitmap | SubtitleFormat::Unsupported => None,
    }
}

pub use crate::language::{ISO_639_1_CODES, normalize_language};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_from_codec_maps_known_codecs() {
        assert_eq!(format_from_codec("subrip"), SubtitleFormat::Srt);
        assert_eq!(format_from_codec("mov_text"), SubtitleFormat::Srt);
        assert_eq!(format_from_codec("ass"), SubtitleFormat::Ass);
        assert_eq!(format_from_codec("ssa"), SubtitleFormat::Ass);
        assert_eq!(format_from_codec("webvtt"), SubtitleFormat::Vtt);
        assert_eq!(
            format_from_codec("hdmv_pgs_subtitle"),
            SubtitleFormat::Bitmap
        );
        assert_eq!(format_from_codec("dvd_subtitle"), SubtitleFormat::Bitmap);
        assert_eq!(
            format_from_codec("dvb_subtitle"),
            SubtitleFormat::Unsupported
        );
        assert_eq!(format_from_codec("SUBRIP"), SubtitleFormat::Srt);
    }

    #[test]
    fn format_label_round_trips_normalized_names() {
        assert_eq!(format_label(SubtitleFormat::Srt, None), "srt");
        assert_eq!(format_label(SubtitleFormat::Ass, None), "ass");
        assert_eq!(format_label(SubtitleFormat::Vtt, None), "vtt");
        assert_eq!(
            format_label(SubtitleFormat::Bitmap, Some("hdmv_pgs_subtitle")),
            "hdmv_pgs_subtitle"
        );
        assert_eq!(
            format_label(SubtitleFormat::Unsupported, Some("dvb_subtitle")),
            "dvb_subtitle"
        );
        assert_eq!(format_label(SubtitleFormat::Unsupported, None), "unknown");
    }

    #[test]
    fn native_extension_matches_formats() {
        assert_eq!(native_extension(SubtitleFormat::Srt), Some("srt"));
        assert_eq!(native_extension(SubtitleFormat::Ass), Some("ass"));
        assert_eq!(native_extension(SubtitleFormat::Vtt), Some("vtt"));
        assert_eq!(native_extension(SubtitleFormat::Bitmap), None);
        assert_eq!(native_extension(SubtitleFormat::Unsupported), None);
    }

    #[test]
    fn normalize_language_maps_codes_and_names() {
        assert_eq!(normalize_language("AR").as_deref(), Some("ar"));
        assert_eq!(normalize_language(" en ").as_deref(), Some("en"));
        assert_eq!(normalize_language("eng").as_deref(), Some("en"));
        assert_eq!(normalize_language("deu").as_deref(), Some("de"));
        assert_eq!(normalize_language("Arabic").as_deref(), Some("ar"));
        assert_eq!(normalize_language("french").as_deref(), Some("fr"));
    }

    #[test]
    fn burnable_bitmap_requires_embedded_bitmap_with_stream_index() {
        assert_eq!(
            burnable_bitmap_stream_index("embedded", "hdmv_pgs_subtitle", Some(4)),
            Some(4)
        );
        assert_eq!(
            burnable_bitmap_stream_index("embedded", "dvd_subtitle", Some(2)),
            Some(2)
        );
        assert_eq!(
            burnable_bitmap_stream_index("external", "hdmv_pgs_subtitle", Some(4)),
            None
        );
        assert_eq!(
            burnable_bitmap_stream_index("embedded", "hdmv_pgs_subtitle", None),
            None
        );
        assert_eq!(
            burnable_bitmap_stream_index("embedded", "srt", Some(1)),
            None
        );
        assert!(is_burnable_bitmap("embedded", "dvd_subtitle", Some(2)));
        assert!(!is_burnable_bitmap("embedded", "dvd_subtitle", None));
    }

    #[test]
    fn normalize_language_rejects_unknown_values() {
        // Two ASCII letters that are not ISO 639-1 must not be accepted.
        assert_eq!(normalize_language("xx"), None);
        assert_eq!(normalize_language("zz"), None);
        assert_eq!(normalize_language("klingon"), None);
        assert_eq!(normalize_language("12"), None);
    }
}
