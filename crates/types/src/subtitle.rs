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

/// Normalize a user-supplied language (an ISO 639 code or common English name)
/// to a lowercase ISO 639-1 code, e.g. `"Arabic"`/`"ara"`/`"AR"` → `"ar"`.
/// Unknown input returns `None` — never a guess.
pub fn normalize_language(input: &str) -> Option<String> {
    let s = input.trim().to_lowercase();
    if s.len() == 2 && ISO_639_1_CODES.contains(&s.as_str()) {
        return Some(s);
    }
    if let Some((_, code)) = THREE_TO_TWO.iter().find(|(three, _)| *three == s) {
        return Some((*code).to_owned());
    }
    if let Some((_, code)) = LANGUAGE_NAMES.iter().find(|(name, _)| *name == s) {
        return Some((*code).to_owned());
    }
    None
}

/// ISO 639-1 alpha-2 codes (the full standard set), shared with the
/// sidecar/stream language parser in `mariner-media`.
pub const ISO_639_1_CODES: &[&str] = &[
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

/// ISO 639-2/3 → ISO 639-1 mappings, the spellings seen in filenames and
/// provider payloads.
const THREE_TO_TWO: &[(&str, &str)] = &[
    ("ara", "ar"),
    ("chi", "zh"),
    ("zho", "zh"),
    ("cze", "cs"),
    ("ces", "cs"),
    ("dan", "da"),
    ("dut", "nl"),
    ("nld", "nl"),
    ("eng", "en"),
    ("fin", "fi"),
    ("fre", "fr"),
    ("fra", "fr"),
    ("ger", "de"),
    ("deu", "de"),
    ("gre", "el"),
    ("ell", "el"),
    ("heb", "he"),
    ("hin", "hi"),
    ("hun", "hu"),
    ("ice", "is"),
    ("isl", "is"),
    ("ind", "id"),
    ("ita", "it"),
    ("jpn", "ja"),
    ("kor", "ko"),
    ("nor", "no"),
    ("per", "fa"),
    ("fas", "fa"),
    ("pol", "pl"),
    ("por", "pt"),
    ("rum", "ro"),
    ("ron", "ro"),
    ("rus", "ru"),
    ("spa", "es"),
    ("swe", "sv"),
    ("tha", "th"),
    ("tur", "tr"),
    ("ukr", "uk"),
    ("urd", "ur"),
    ("vie", "vi"),
    ("wel", "cy"),
    ("cym", "cy"),
];

/// Common English language names → ISO 639-1 (lowercased keys).
const LANGUAGE_NAMES: &[(&str, &str)] = &[
    ("arabic", "ar"),
    ("bulgarian", "bg"),
    ("chinese", "zh"),
    ("croatian", "hr"),
    ("czech", "cs"),
    ("danish", "da"),
    ("dutch", "nl"),
    ("english", "en"),
    ("estonian", "et"),
    ("finnish", "fi"),
    ("french", "fr"),
    ("german", "de"),
    ("greek", "el"),
    ("hebrew", "he"),
    ("hindi", "hi"),
    ("hungarian", "hu"),
    ("icelandic", "is"),
    ("indonesian", "id"),
    ("italian", "it"),
    ("japanese", "ja"),
    ("korean", "ko"),
    ("latvian", "lv"),
    ("lithuanian", "lt"),
    ("norwegian", "no"),
    ("persian", "fa"),
    ("polish", "pl"),
    ("portuguese", "pt"),
    ("romanian", "ro"),
    ("russian", "ru"),
    ("serbian", "sr"),
    ("slovak", "sk"),
    ("slovenian", "sl"),
    ("spanish", "es"),
    ("swedish", "sv"),
    ("thai", "th"),
    ("turkish", "tr"),
    ("ukrainian", "uk"),
    ("urdu", "ur"),
    ("vietnamese", "vi"),
    ("welsh", "cy"),
];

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
