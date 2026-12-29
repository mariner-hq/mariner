//! Shared language-code normalization and supported-language vocabulary.
//!
//! Used by subtitles, per-library content language, and metadata localization
//! so all three speak one ISO 639-1 vocabulary.

/// Normalize a user-supplied language (an ISO 639 code or common English name)
/// to a lowercase ISO 639-1 code, e.g. `"Arabic"`/`"ara"`/`"AR"` → `"ar"`.
/// Unknown input returns `None` — never a guess.
pub fn normalize_language(input: &str) -> Option<String> {
    let s = input.trim().to_lowercase().replace('_', "-");
    if s.is_empty() {
        return None;
    }
    // BCP 47 / locale tags: validate subtags are alphanumeric and use the base
    // language subtag for the shared two-letter vocabulary (`ar-SA` -> `ar`).
    let mut parts = s.split('-');
    let base = parts.next()?;
    if parts.any(|part| part.is_empty() || !part.chars().all(|c| c.is_ascii_alphanumeric())) {
        return None;
    }
    if base.len() == 2 && ISO_639_1_CODES.contains(&base) {
        return Some(base.to_owned());
    }
    if let Some((_, code)) = THREE_TO_TWO.iter().find(|(three, _)| *three == base) {
        return Some((*code).to_owned());
    }
    if let Some((_, code)) = LANGUAGE_NAMES.iter().find(|(name, _)| *name == base) {
        return Some((*code).to_owned());
    }
    None
}

/// Base spellings accepted by `normalize_language` for a canonical code.
/// Indexed candidate queries can match legacy metadata before limiting rows.
pub fn language_aliases(code: &str) -> impl Iterator<Item = &str> {
    std::iter::once(code).chain(
        THREE_TO_TWO
            .iter()
            .chain(LANGUAGE_NAMES)
            .filter_map(move |&(alias, canonical)| (canonical == code).then_some(alias)),
    )
}

/// Languages Mariner ships UI strings for and stores localized metadata in.
/// Aliases/translations outside this set are not persisted.
pub const SUPPORTED_METADATA_LANGUAGES: &[&str] = &["en", "ar", "de", "es", "fr", "pt"];

/// Whether a normalized language code is one of the supported UI/metadata
/// languages.
pub fn is_supported_metadata_language(code: &str) -> bool {
    SUPPORTED_METADATA_LANGUAGES.contains(&code)
}

/// Map an ISO 3166-1 country code to one of Mariner's supported metadata
/// languages when the country has an obvious primary language. Unknown or
/// multilingual countries return `None` rather than guessing.
pub fn country_supported_language(code: &str) -> Option<&'static str> {
    match code.to_ascii_uppercase().as_str() {
        "US" | "GB" | "AU" | "NZ" | "IE" => Some("en"),
        "SA" | "EG" | "AE" | "QA" | "KW" | "BH" | "OM" | "JO" | "LB" | "SY" | "IQ" | "MA"
        | "DZ" | "TN" | "LY" | "SD" | "YE" | "PS" => Some("ar"),
        "DE" | "AT" => Some("de"),
        "ES" | "MX" | "AR" | "CO" | "CL" | "PE" | "VE" | "EC" | "GT" | "DO" | "HN" | "PY"
        | "SV" | "NI" | "CR" | "PA" | "UY" | "PR" => Some("es"),
        "FR" | "BE" | "LU" | "MC" | "SN" | "CI" | "CM" | "MG" | "HT" => Some("fr"),
        "PT" | "BR" | "AO" | "MZ" => Some("pt"),
        _ => None,
    }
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
    fn accepts_bcp47_and_maps_to_base_iso639_1() {
        assert_eq!(normalize_language("ar-SA").as_deref(), Some("ar"));
        assert_eq!(normalize_language("EN_us").as_deref(), Some("en"));
        assert_eq!(normalize_language("ara").as_deref(), Some("ar"));
        assert_eq!(normalize_language("Arabic").as_deref(), Some("ar"));
        assert_eq!(normalize_language("ar--SA"), None);
        assert_eq!(normalize_language("klingon"), None);
        assert!(is_supported_metadata_language("ar"));
        assert!(!is_supported_metadata_language("ja"));
    }

    #[test]
    fn maps_countries_to_supported_languages_without_guessing() {
        assert_eq!(country_supported_language("SA"), Some("ar"));
        assert_eq!(country_supported_language("US"), Some("en"));
        assert_eq!(country_supported_language("XX"), None);
    }
}
