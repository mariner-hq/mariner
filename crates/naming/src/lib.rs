//! Media filename parser: extracts the title, year, season/episode numbers and
//! album/artist hints from a file path. It runs before any network call, so the
//! parsed query is what the providers search for.

#![cfg_attr(test, allow(clippy::panic))]
use mariner_types::LibraryType;
use std::path::Path;

pub use mariner_types::ParsedFilename;

/// Returns `None` when the path has no usable title — no extension, or a
/// purely numeric stem.
pub fn parse_filename(path: &Path, library_type: &LibraryType) -> Option<ParsedFilename> {
    match library_type {
        LibraryType::Movie => parse_movie(path),
        LibraryType::Tv => parse_tv(path),
        LibraryType::Music => parse_music(path),
        LibraryType::Other => None,
    }
}

const QUALITY_TOKENS: &[&str] = &[
    "1080p",
    "720p",
    "2160p",
    "4k",
    "480p",
    "576p",
    "bluray",
    "blu-ray",
    "web-dl",
    "webrip",
    "hdrip",
    "brrip",
    "dvdrip",
    "x264",
    "x265",
    "hevc",
    "h264",
    "h265",
    "dts",
    "ac3",
    "aac",
    "mp3",
    "flac",
    "remux",
    "extended",
    "remastered",
    "directors cut",
    "theatrical",
    "proper",
    "repack",
    "internal",
    "limited",
    "multi",
    "truehd",
    "atmos",
    "hdr",
    "dv",
    "10bit",
    "8bit",
    "hdr10",
    "hdr10+",
    "dolby vision",
    "ws",
    "dubbed",
    "subbed",
    // Fused codec+channel tokens from scene rips ("AAC5.1" splits into "AAC5"
    // + "1" on the dot); without them the channel digit leaks into the title.
    "aac5",
    "ac35",
    "dts5",
    "dd5",
    "eac35",
];

/// Strip a leading `[...]` release-group tag, e.g. `[Group] Movie Name`.
fn strip_group_tags(stem: &str) -> String {
    let s = stem.trim();
    if s.starts_with('[')
        && let Some(end) = s.find(']')
    {
        return s[end + 1..].trim().to_string();
    }
    s.to_string()
}

/// Strip a trailing `[...]` group tag (`...-[YTS.MX]`, `... [YIFY]`). The group
/// contains brackets and dots, so [`strip_group_suffix`] cannot catch it.
fn strip_trailing_group_tag(stem: &str) -> String {
    if let Some(start) = stem.rfind('[') {
        let before = stem[..start].trim_end();
        return before.trim_end_matches(['-', ' ', '.', '_']).to_string();
    }
    stem.to_string()
}

/// Remove known quality/encoding tokens, case-insensitively.
fn strip_quality_tokens(input: &str) -> String {
    let normalized = input.replace([' ', '-', '_'], ".");
    let tokens: Vec<&str> = normalized.split('.').filter(|t| !t.is_empty()).collect();

    // Keep only non-quality tokens. A lone digit right after a removed token is
    // the channel count of a fused codec token ("AAC5.1" → "AAC5" + "1") and is
    // dropped too; a digit after a real title word ("Mission Impossible 2") stays.
    let mut prev_removed = false;
    let filtered: Vec<&str> = tokens
        .into_iter()
        .filter(|t| {
            let lower = t.to_lowercase();
            let is_quality = QUALITY_TOKENS.iter().any(|qt| qt.to_lowercase() == lower);
            let is_channel_digit =
                prev_removed && t.len() == 1 && t.chars().all(|c| c.is_ascii_digit());
            let drop = is_quality || is_channel_digit;
            prev_removed = drop;
            !drop
        })
        .collect();

    strip_group_suffix(&filtered.join(" "))
}

/// Replace dots and underscores with spaces, then collapse whitespace.
fn normalize_spaces(input: &str) -> String {
    let s = input.replace(['.', '_'], " ");
    let words: Vec<&str> = s.split_whitespace().collect();
    words.join(" ")
}

/// Extract a year, trying a parenthesized form first and then a standalone
/// token; returns the string with the year removed plus the year.
fn extract_year(input: &str) -> (String, Option<i64>) {
    if let Some(start) = input.find(" (19") {
        let rest = &input[start..];
        // `get` rather than indexing: the 4-byte window can cut a multi-byte
        // code point, and filenames are arbitrary UTF-8.
        if let Some(candidate) = rest.get(2..6)
            && let Ok(year) = candidate.parse::<i64>()
            && (1900..=2099).contains(&year)
            && rest.as_bytes().get(6) == Some(&b')')
        {
            let before = &input[..start];
            let after = &input[start + 7..];
            return (format!("{}{}", before.trim_end(), after), Some(year));
        }
    }
    if let Some(start) = input.find(" (20") {
        let rest = &input[start..];
        if let Some(candidate) = rest.get(2..6)
            && let Ok(year) = candidate.parse::<i64>()
            && (1900..=2099).contains(&year)
            && rest.as_bytes().get(6) == Some(&b')')
        {
            let before = &input[..start];
            let after = &input[start + 7..];
            return (format!("{}{}", before.trim_end(), after), Some(year));
        }
    }

    let tokens: Vec<&str> = input.split(&['.', ' ', '-', '_'][..]).collect();
    for (i, token) in tokens.iter().enumerate() {
        if let Ok(year) = token.parse::<i64>()
            && (1900..=2099).contains(&year)
        {
            // Only a standalone token counts — embedded digits are part of a title.
            if i > 0 || i < tokens.len() - 1 {
                let mut remaining = tokens.clone();
                remaining.remove(i);
                return (remaining.join(" "), Some(year));
            }
        }
    }

    (input.to_string(), None)
}

/// Curated groups (lowercased) stripped even in mixed case: scene groups
/// routinely title-case their tag ("GalaxyRG"), which the all-caps rule misses.
const KNOWN_RELEASE_GROUPS: &[&str] = &[
    "yts",
    "yify",
    "rarbg",
    "galaxyrg",
    "fgt",
    "evo",
    "sparks",
    "ion10",
    "tbs",
    "ctrlhd",
    "psig",
    "cmrg",
    "mteam",
    "hive",
    "djm",
    "qoq",
    "unveil",
    "alex",
    "playnow",
    "blutopia",
    "framestor",
    "ww",
];

/// Strip a trailing `-GroupName`, but only when the suffix plausibly is a
/// release group: all-caps alphanumeric with a letter (`YIFY`, `ION10`) or a
/// curated name (`GalaxyRG`). Hyphenated title words like "Duqqi" are kept.
fn strip_group_suffix(stem: &str) -> String {
    if let Some(pos) = stem.rfind('-') {
        let suffix = &stem[pos + 1..];
        if is_release_group_suffix(suffix) {
            return stem[..pos].trim().to_string();
        }
    }
    stem.to_string()
}

/// All-caps alphanumeric with at least one letter (digits allowed — `ION10`),
/// or a curated group name matched case-insensitively. Bounded at 15 chars so a
/// long all-caps title word isn't eaten.
fn is_release_group_suffix(suffix: &str) -> bool {
    if suffix.is_empty() || suffix.len() > 15 || !suffix.chars().all(|c| c.is_alphanumeric()) {
        return false;
    }
    let all_caps_with_letter = suffix.chars().any(|c| c.is_alphabetic())
        && suffix
            .chars()
            .all(|c| c.is_ascii_digit() || c.is_uppercase());
    if all_caps_with_letter {
        return true;
    }
    KNOWN_RELEASE_GROUPS
        .iter()
        .any(|g| g.eq_ignore_ascii_case(suffix))
}

fn parse_movie(path: &Path) -> Option<ParsedFilename> {
    let stem = file_stem(path)?;
    if stem.is_empty() || stem.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }

    let cleaned = strip_group_tags(stem);
    let cleaned = strip_trailing_group_tag(&cleaned);
    let cleaned = strip_group_suffix(&cleaned);
    let cleaned = strip_quality_tokens(&cleaned);
    let cleaned = normalize_spaces(&cleaned);

    let (title, mut year) = extract_year(&cleaned);

    // With no year in the filename, try the parent directory — but only when its
    // name overlaps the stem, so a generic "My Movies (2000)" container cannot
    // assign its year to everything inside.
    if year.is_none()
        && let Some(parent_name) = path
            .parent()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
    {
        year = extract_year_from_parent_dir(parent_name, stem);
    }

    let title = title.trim().to_string();
    if title.is_empty() || title.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }

    Some(ParsedFilename {
        title,
        year,
        season: None,
        episodes: vec![],
        album_hint: None,
        artist_hint: None,
        track_number: None,
    })
}

fn parse_tv(path: &Path) -> Option<ParsedFilename> {
    let stem = file_stem(path)?;
    if stem.is_empty() {
        return None;
    }

    let cleaned = strip_group_tags(stem);
    let cleaned = strip_trailing_group_tag(&cleaned);
    let cleaned = strip_quality_tokens(&cleaned);

    if let Some((title, season, episodes)) = try_sxxeyy(&cleaned) {
        let title = title.trim();
        // Resolve show directory: parent for flat (Show/S01E01.mkv),
        // grandparent for nested (Show/Season 1/E01.mkv).
        let parent_name = path
            .parent()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str());
        let parent_is_season = parent_name
            .map(|n| parse_season_from_dir(n).is_some())
            .unwrap_or(false);
        let show_dir_name = if parent_is_season {
            path.parent()
                .and_then(|p| p.parent())
                .and_then(|p| p.file_name())
                .and_then(|n| n.to_str())
        } else {
            parent_name
        };
        let title = if title.is_empty() {
            show_dir_name.unwrap_or("")
        } else {
            title
        };
        // Strip a "(YYYY)" suffix from a directory-derived title; the year was
        // captured separately.
        let title = strip_dir_year_suffix(title.trim());
        if title.is_empty() {
            return None;
        }
        return Some(ParsedFilename {
            title,
            year: show_dir_name.and_then(|d| extract_year_from_parent_dir(d, stem)),
            season: Some(season),
            episodes,
            album_hint: None,
            artist_hint: None,
            track_number: None,
        });
    }

    if let Some((title, season, episodes)) = try_nxmm(&cleaned) {
        let title = title.trim_end_matches(&[' ', '.', '-', '_'][..]);
        let title = normalize_spaces(title).trim().to_string();
        if title.is_empty() {
            return None;
        }
        return Some(ParsedFilename {
            title,
            year: path
                .parent()
                .and_then(|p| p.file_name())
                .and_then(|n| n.to_str())
                .and_then(|d| extract_year_from_parent_dir(d, stem)),
            season: Some(season),
            episodes,
            album_hint: None,
            artist_hint: None,
            track_number: None,
        });
    }

    // Season from the parent directory, with the show name from the grandparent.
    if let Some(parent) = path
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        && let Some(season) = parse_season_from_dir(parent)
    {
        let show_name_raw = path
            .parent()
            .and_then(|p| p.parent())
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .filter(|s| !s.is_empty())?;

        // Year from the raw directory name, before the suffix is stripped.
        let dir_year = extract_year_from_dir(show_name_raw);
        let show_name = strip_dir_year_suffix(show_name_raw);
        if show_name.is_empty() {
            return None;
        }

        if let Some(ep) = extract_episode_from_stem(&cleaned) {
            return Some(ParsedFilename {
                title: show_name.clone(),
                year: dir_year,
                season: Some(season),
                episodes: vec![ep],
                album_hint: None,
                artist_hint: None,
                track_number: None,
            });
        }
        // No recognizable episode number — still return the show and season,
        // just without an episode link.
        return Some(ParsedFilename {
            title: show_name,
            year: dir_year,
            season: Some(season),
            episodes: vec![],
            album_hint: None,
            artist_hint: None,
            track_number: None,
        });
    }

    // Flat layout with an episode-prefixed stem and no season marker
    // ("Show/EP01.Title.mkv", "Show/1 - Title.mkv"): the show comes from the
    // parent directory and the season defaults to 1.
    if let Some(ep) = extract_flat_episode(stem) {
        let show_name_raw = path
            .parent()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .filter(|s| !s.is_empty())?;
        // An extras subfolder is never a show root — an "E01.mkv" under
        // "Example Title/Specials/" must not scaffold a fake show named "Specials".
        if is_non_show_dir(show_name_raw) {
            return None;
        }
        let dir_year = extract_year_from_dir(show_name_raw);
        let show_name = strip_dir_year_suffix(show_name_raw);
        if show_name.is_empty() {
            return None;
        }
        return Some(ParsedFilename {
            title: show_name,
            year: dir_year,
            season: Some(1),
            episodes: vec![ep],
            album_hint: None,
            artist_hint: None,
            track_number: None,
        });
    }

    None
}

/// Directory names that are never a show root; files directly under them are
/// extras, not flat episodes of a fake show. Season-numbered subdirs are handled
/// above, so this guard applies to the flat branch only.
fn is_non_show_dir(name: &str) -> bool {
    let lower = name.to_lowercase();
    matches!(
        lower.as_str(),
        "specials"
            | "extras"
            | "dvd extras"
            | "bonus"
            | "bonus features"
            | "features"
            | "behind the scenes"
            | "deleted scenes"
            | "interviews"
            | "trailers"
            | "special features"
            | "the movie"
            | "movie"
            | "seasons"
    )
}

/// Episode number from a FLAT-layout stem with no SxxEyy/NxMM/season marker:
/// the "EP01."/"E01." prefix, or a 1–3 digit number followed by a dash or dot.
/// Works on the raw stem because quality-token stripping normalizes the
/// separators away, and the strict separators keep titles like "2001" and
/// "Example Title" from being read as episodes.
fn extract_flat_episode(stem: &str) -> Option<i64> {
    let trimmed = stem.trim();

    // "EP"/"Ep"/"ep" prefix: "EP01...", "EP 1...", "ep1...".
    let lower = trimmed.to_lowercase();
    if let Some(rest) = lower.strip_prefix("ep") {
        let rest = rest.trim_start_matches([' ', '.', '-', '_']);
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if !digits.is_empty() {
            return digits.parse::<i64>().ok();
        }
    }

    // Bare "E##"/"e##" prefix ("E01.Pilot.mkv"), mirroring the EP form; safe
    // because a following non-digit ("Elementary", "E.T.") yields no match.
    if let Some(rest) = lower.strip_prefix('e') {
        let rest = rest.trim_start_matches([' ', '.', '-', '_']);
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if !digits.is_empty() {
            return digits.parse::<i64>().ok();
        }
    }

    // Leading number + dash/dot separator: "1 - Title", "01.Title". "2001" and
    // "Example Title" (a space, no dash) are not episode markers.
    let digits_end = trimmed.chars().take_while(|c| c.is_ascii_digit()).count();
    if (1..=3).contains(&digits_end) {
        let after = &trimmed[digits_end..];
        if after.trim_start().starts_with(['-', '.']) {
            return trimmed[..digits_end].parse::<i64>().ok();
        }
    }

    None
}

/// Match `SxxEyy` (e.g. "Show.Name.S01E02" or "Show Name S01E02E03"), returning
/// the title before the marker, the season and the episodes.
fn try_sxxeyy(input: &str) -> Option<(&str, i64, Vec<i64>)> {
    let upper = input.to_uppercase();
    let re_pattern = regex_find_se(&upper);
    if let Some((start, s_num, eps)) = re_pattern {
        // `start` indexes the uppercased copy, which can be longer than the
        // original (`ß` → `SS`), so clamp to a char boundary before slicing.
        let mut title_end = start.min(input.len());
        while title_end > 0 && !input.is_char_boundary(title_end) {
            title_end -= 1;
        }
        let title = input[..title_end].trim();
        return Some((title, s_num, eps));
    }
    None
}

/// Simple manual regex for SxxEyy (avoids adding regex dependency).
fn regex_find_se(input: &str) -> Option<(usize, i64, Vec<i64>)> {
    let bytes = input.as_bytes();
    for i in 0..bytes.len().saturating_sub(3) {
        // One or more season digits, so both "S01E02" and single-digit "S1E02"
        // parse.
        if (bytes[i] == b'S' || bytes[i] == b's') && bytes[i + 1].is_ascii_digit() {
            let s_start = i + 1;
            let mut s_end = s_start;
            while s_end < bytes.len() && bytes[s_end].is_ascii_digit() {
                s_end += 1;
            }
            let s_num: i64 = input[s_start..s_end].parse().ok()?;

            // Allow one separator between the season digits and the `E`
            // ("S01.E01", "S01-E01"), a common scene convention.
            let mut e_pos = s_end;
            if e_pos < bytes.len()
                && matches!(bytes[e_pos], b'-' | b'.' | b'_' | b' ')
                && e_pos + 1 < bytes.len()
                && (bytes[e_pos + 1] == b'E' || bytes[e_pos + 1] == b'e')
            {
                e_pos += 1;
            }

            if e_pos < bytes.len() && (bytes[e_pos] == b'E' || bytes[e_pos] == b'e') {
                let mut eps = Vec::new();
                let mut pos = e_pos + 1;
                while pos < bytes.len() && bytes[pos].is_ascii_digit() {
                    let ep_start = pos;
                    while pos < bytes.len() && bytes[pos].is_ascii_digit() {
                        pos += 1;
                    }
                    if let Ok(ep) = input[ep_start..pos].parse::<i64>() {
                        eps.push(ep);
                    }
                    // Skip non-digits until the next `E` (next episode prefix)
                    // or a digit (bare continuation like S01E01-02).
                    while pos < bytes.len()
                        && bytes[pos] != b'E'
                        && bytes[pos] != b'e'
                        && !bytes[pos].is_ascii_digit()
                    {
                        pos += 1;
                    }
                    if pos < bytes.len() && (bytes[pos] == b'E' || bytes[pos] == b'e') {
                        pos += 1; // skip the E, continue reading next episode
                    } else if pos < bytes.len() && bytes[pos].is_ascii_digit() {
                        // Bare digit after a separator (S01E01-02 style) only
                        // counts when the previous char is a separator.
                        if pos > 0 && matches!(bytes[pos - 1], b'-' | b'.' | b'_' | b' ') {
                            continue; // read digits as next episode
                        }
                        break;
                    } else {
                        break;
                    }
                }
                if !eps.is_empty() {
                    return Some((i, s_num, eps));
                }
            }
        }
    }
    None
}

/// Match the `NxMM` pattern (e.g. "Show.Name.1x02").
fn try_nxmm(input: &str) -> Option<(&str, i64, Vec<i64>)> {
    let bytes = input.as_bytes();
    for i in 0..bytes.len().saturating_sub(3) {
        if bytes[i].is_ascii_digit()
            && i + 1 < bytes.len()
            && bytes[i + 1] == b'x'
            && i + 2 < bytes.len()
            && bytes[i + 2].is_ascii_digit()
        {
            // Only match if preceded by a non-alphanumeric or at start
            if i > 0 && bytes[i - 1].is_ascii_alphanumeric() {
                continue;
            }

            let s_num: i64 = (bytes[i] as char).to_string().parse().ok()?;
            let ep_start = i + 2;
            let mut ep_end = ep_start;
            while ep_end < bytes.len() && bytes[ep_end].is_ascii_digit() {
                ep_end += 1;
            }
            let ep_num: i64 = input[ep_start..ep_end].parse().ok()?;

            let title = &input[..i].trim();
            return Some((title, s_num, vec![ep_num]));
        }
    }
    None
}

/// Season number from a directory name: "Season 3", "Season03", "Season.1",
/// "Series 1", "s01", "S.4".
pub fn parse_season_from_dir(dir_name: &str) -> Option<i64> {
    let lower = dir_name.to_lowercase();

    // Word prefixes before the bare "s", so random s-words don't false-match.
    for prefix in &["season", "series"] {
        if let Some(rest) = lower.strip_prefix(prefix)
            && let Some(num) = extract_digits_after_optional_separators(rest)
        {
            return Some(num);
        }
    }

    if let Some(rest) = lower.strip_prefix('s')
        && let Some(num) = extract_digits_after_optional_separators(rest)
    {
        return Some(num);
    }

    None
}

/// After a prefix like "season" or "s", skip separators (space, dot,
/// underscore, dash), then read a contiguous run of digits.
fn extract_digits_after_optional_separators(input: &str) -> Option<i64> {
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;

    while i < chars.len() && matches!(chars[i], ' ' | '.' | '_' | '-') {
        i += 1;
    }

    let start = i;
    while i < chars.len() && chars[i].is_ascii_digit() {
        i += 1;
    }

    if start < i {
        let digits: String = chars[start..i].iter().collect();
        digits.parse::<i64>().ok()
    } else {
        None
    }
}

/// Episode number from a stem: "02 - Title", "2", "E05"/"e05", "Ep01"/"ep01".
fn extract_episode_from_stem(stem: &str) -> Option<i64> {
    let trimmed = stem.trim();

    // "Exx" or "exx" — episode marker when season is in parent directory.
    let lower = trimmed.to_lowercase();
    if let Some(rest) = lower.strip_prefix('e') {
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if !digits.is_empty() {
            return digits.parse::<i64>().ok();
        }
    }

    // "Epxx" or "epxx" — alternate episode marker.
    if let Some(rest) = lower.strip_prefix("ep") {
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if !digits.is_empty() {
            return digits.parse::<i64>().ok();
        }
    }

    // Try leading digits: "02" or "2 - Title"
    let digits_end = trimmed.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits_end > 0 && digits_end <= 3 {
        return trimmed[..digits_end].parse::<i64>().ok();
    }
    None
}

/// Strip a trailing " (YYYY)" suffix from a directory-derived title.
fn strip_dir_year_suffix(title: &str) -> String {
    let title = title.trim();
    if let Some(open) = title.rfind(" (") {
        let after = &title[open + 2..];
        if after.ends_with(')') && after.len() == 5 && after[..4].parse::<i64>().is_ok() {
            return title[..open].trim().to_string();
        }
    }
    title.to_string()
}

/// Release year from a directory name ("Movie Name (2009)", "Show Name 2020").
/// Only 1900–2099 counts, so season numbers and other numeric tokens don't
/// false-positive.
fn extract_year_from_dir(dir_name: &str) -> Option<i64> {
    if let Some(start) = dir_name.rfind('(') {
        let after = &dir_name[start + 1..];
        if let Some(end) = after.find(')') {
            let candidate = after[..end].trim();
            if let Ok(year) = candidate.parse::<i64>()
                && (1900..=2099).contains(&year)
            {
                return Some(year);
            }
        }
    }
    for word in dir_name.split(&[' ', '.', '_', '-', '(', ')'][..]) {
        if let Ok(year) = word.parse::<i64>()
            && (1900..=2099).contains(&year)
            && word.len() == 4
        {
            return Some(year);
        }
    }
    None
}

/// Year from a parent directory name, but only when the directory (minus the
/// year) meaningfully overlaps the stem — a generic "My Movies Collection (2000)"
/// must not date every file inside it.
fn extract_year_from_parent_dir(dir_name: &str, file_stem: &str) -> Option<i64> {
    let year = extract_year_from_dir(dir_name)?;
    let dir_clean = strip_dir_year_suffix(dir_name);
    if names_overlap(&dir_clean, file_stem) {
        Some(year)
    } else {
        None
    }
}

/// Whether two names share a meaningful overlap: 4+ consecutive characters or
/// 75% of the shorter name's characters, case-insensitively.
fn names_overlap(a: &str, b: &str) -> bool {
    let a = a.to_lowercase();
    let b = b.to_lowercase();

    for i in 0..a.len().saturating_sub(3) {
        for j in 0..b.len().saturating_sub(3) {
            let mut k = 0;
            while i + k < a.len() && j + k < b.len() && a.as_bytes()[i + k] == b.as_bytes()[j + k] {
                k += 1;
            }
            if k >= 4 {
                return true;
            }
        }
    }

    let (shorter, longer) = if a.len() <= b.len() {
        (&a, &b)
    } else {
        (&b, &a)
    };
    if shorter.is_empty() {
        return false;
    }
    let mut matched = 0usize;
    let mut li = 0usize;
    for sc in shorter.chars() {
        while li < longer.len() {
            if longer.as_bytes()[li] == sc as u8 {
                matched += 1;
                li += 1;
                break;
            }
            li += 1;
        }
    }
    matched as f64 / shorter.len() as f64 >= 0.75
}

fn parse_music(path: &Path) -> Option<ParsedFilename> {
    let stem = file_stem(path)?;
    if stem.is_empty() {
        return None;
    }

    let (cleaned, track_number) = extract_track_number(stem);

    let (album_hint, artist_hint) = extract_album_artist_hints(path);

    let title = normalize_spaces(&cleaned).trim().to_string();
    if title.is_empty() {
        return None;
    }

    Some(ParsedFilename {
        title,
        year: None,
        season: None,
        episodes: vec![],
        album_hint,
        artist_hint,
        track_number,
    })
}

/// Leading track number: "01 Track Name" → 1, "1-01 Track" → 1.
fn extract_track_number(stem: &str) -> (String, Option<i64>) {
    let trimmed = stem.trim();

    // Disc-track ("D-DD ") first, since it is the more specific form.
    if let Some(rest) = try_disc_track(trimmed) {
        return rest;
    }

    if let Some(rest) = try_track_prefix(trimmed) {
        return rest;
    }

    (trimmed.to_string(), None)
}

fn try_track_prefix(input: &str) -> Option<(String, Option<i64>)> {
    let digits_end = input.chars().take_while(|c| c.is_ascii_digit()).count();
    if (1..=3).contains(&digits_end)
        && let Ok(num) = input[..digits_end].parse::<i64>()
    {
        let after = input[digits_end..].trim();
        let after = after.trim_start_matches(&[' ', '.', '-', '_'][..]);
        return Some((after.to_string(), Some(num)));
    }
    None
}

fn try_disc_track(input: &str) -> Option<(String, Option<i64>)> {
    let bytes = input.as_bytes();
    for i in 0..bytes.len().saturating_sub(2) {
        if bytes[i].is_ascii_digit()
            && (i == 0 || !bytes[i - 1].is_ascii_digit())  // first digit of a number or start of string
            && bytes[i + 1] == b'-'
            && i + 2 < bytes.len()
            && bytes[i + 2].is_ascii_digit()
        {
            // Read the disc number; only the number after the dash is the track.
            let mut d = i;
            while d < bytes.len() && bytes[d].is_ascii_digit() {
                d += 1;
            }
            let track_start = d + 1; // after the dash
            if track_start >= bytes.len() || !bytes[track_start].is_ascii_digit() {
                continue;
            }
            let mut track_end = track_start;
            while track_end < bytes.len() && bytes[track_end].is_ascii_digit() {
                track_end += 1;
            }
            if let Ok(track) = input[track_start..track_end].parse::<i64>() {
                let after = input[track_end..].trim();
                let after = after.trim_start_matches(&[' ', '.', '-', '_'][..]);
                return Some((after.to_string(), Some(track)));
            }
        }
    }
    None
}

/// Album and artist hints from the directory structure.
fn extract_album_artist_hints(path: &Path) -> (Option<String>, Option<String>) {
    // Parent dir is the album, grandparent the artist (Artist/Album/track.mp3).
    let parent = path
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str());
    let grandparent = path
        .parent()
        .and_then(|p| p.parent())
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str());

    if let Some(parent_name) = parent {
        if let Some(dash) = parent_name.find(" - ") {
            let artist = parent_name[..dash].trim().to_string();
            let album = parent_name[dash + 3..].trim().to_string();
            if !artist.is_empty() && !album.is_empty() {
                return (Some(album), Some(artist));
            }
        }

        if let Some(gp) = grandparent {
            return (Some(parent_name.to_string()), Some(gp.to_string()));
        }

        return (Some(parent_name.to_string()), None);
    }

    (None, None)
}

fn file_stem(path: &Path) -> Option<&str> {
    path.file_stem().and_then(|s| s.to_str())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    /// A scene-rip name whose trailing group tag and fused codec+channel tokens
    /// used to pollute the search title.
    #[test]
    fn movie_scene_rip_with_trailing_group_and_codec_channels() {
        let result = parse_filename(
            Path::new(
                "/movies/Bad Boys (1995)/Bad.Boys.1995.1080p.BluRay.x264.AAC5.1-[YTS.MX].mp4",
            ),
            &LibraryType::Movie,
        )
        .expect("should parse");
        assert_eq!(result.title, "Bad Boys");
        assert_eq!(result.year, Some(1995));
    }

    #[test]
    fn movie_scene_rip_spaced_group_tag() {
        let result = parse_filename(
            Path::new("/movies/Example Title (1999)/Example.Title.1999.720p [YIFY].mkv"),
            &LibraryType::Movie,
        )
        .expect("should parse");
        assert_eq!(result.title, "Example Title");
        assert_eq!(result.year, Some(1999));
    }

    #[test]
    fn movie_clean_name_with_parenthesized_year() {
        let result = parse_filename(
            Path::new("/movies/Example Title (2010).mkv"),
            &LibraryType::Movie,
        )
        .expect("should parse");
        assert_eq!(result.title, "Example Title");
        assert_eq!(result.year, Some(2010));
    }

    #[test]
    fn movie_scene_release_with_dots_and_year() {
        let result = parse_filename(
            Path::new("/movies/Example Title.2010.1080p.BluRay.x264-GROUP.mkv"),
            &LibraryType::Movie,
        )
        .expect("should parse");
        assert_eq!(result.title, "Example Title");
        assert_eq!(result.year, Some(2010));
    }

    #[test]
    fn movie_with_year_in_title() {
        let result = parse_filename(
            Path::new("/movies/2001 A Space Odyssey (1968).mkv"),
            &LibraryType::Movie,
        )
        .expect("should parse");
        assert_eq!(result.title, "2001 A Space Odyssey");
        assert_eq!(result.year, Some(1968));
    }

    #[test]
    fn movie_without_year() {
        let result = parse_filename(
            Path::new("/movies/Movie.Name.1080p.mkv"),
            &LibraryType::Movie,
        )
        .expect("should parse");
        assert_eq!(result.title, "Movie Name");
        assert_eq!(result.year, None);
    }

    #[test]
    fn movie_with_group_tag_brackets() {
        let result = parse_filename(
            Path::new("/movies/[Group] Movie Name - 01.mkv"),
            &LibraryType::Movie,
        )
        .expect("should parse");
        assert_eq!(result.title, "Movie Name 01");
        assert_eq!(result.year, None);
    }

    #[test]
    fn movie_with_extended_tag() {
        let result = parse_filename(
            Path::new("/movies/Example.Title.2009.EXTENDED.1080p.BluRay.DTS.x264-Group.mkv"),
            &LibraryType::Movie,
        )
        .expect("should parse");
        // "EXTENDED" is a quality token and is dropped. Title-case "Group" is
        // not all-caps or a curated group, so it stays part of the title.
        assert_eq!(result.title, "Example Title Group");
        assert_eq!(result.year, Some(2009));
    }

    /// Hyphenated titles must survive group-suffix stripping: a trailing
    /// `-Word` is only removed when the word is a release group.
    #[test]
    fn strip_group_suffix_preserves_hyphenated_title_words() {
        assert_eq!(strip_group_suffix("El-Asliyyin"), "El-Asliyyin");
        assert_eq!(strip_group_suffix("X-Large"), "X-Large");
        assert_eq!(strip_group_suffix("Andalib el-Duqqi"), "Andalib el-Duqqi");
        // Title-case "Group" is a word, not the all-caps tag "GROUP".
        assert_eq!(strip_group_suffix("Movie-2010-Group"), "Movie-2010-Group");
    }

    #[test]
    fn strip_group_suffix_strips_release_groups() {
        assert_eq!(strip_group_suffix("Movie-2010-YIFY"), "Movie-2010");
        assert_eq!(strip_group_suffix("Movie-2010-GROUP"), "Movie-2010");
        assert_eq!(strip_group_suffix("Movie-2010-ION10"), "Movie-2010");
        assert_eq!(strip_group_suffix("Movie-2010-GalaxyRG"), "Movie-2010");
        assert_eq!(strip_group_suffix("Movie-2010-rarbg"), "Movie-2010");
    }

    /// End-to-end: a hyphenated title with no year to break the suffix survives
    /// parsing.
    #[test]
    fn movie_hyphenated_title_is_preserved() {
        let result = parse_filename(Path::new("/movies/El-Asliyyin.mkv"), &LibraryType::Movie)
            .expect("should parse");
        assert_eq!(result.title, "El Asliyyin");
        assert_eq!(result.year, None);
    }

    /// "X-Men" — "Men" is a title word, not a group; it must be kept.
    #[test]
    fn movie_hyphenated_title_allcaps_prefix_is_preserved() {
        let result = parse_filename(Path::new("/movies/X-Men.mkv"), &LibraryType::Movie)
            .expect("should parse");
        assert_eq!(result.title, "X Men");
        assert_eq!(result.year, None);
    }

    /// End-to-end: an all-caps release-group suffix is stripped even with the
    /// year before it in the stem.
    #[test]
    fn movie_scene_group_suffix_is_stripped() {
        let result = parse_filename(
            Path::new("/movies/Movie-2010-YIFY.mkv"),
            &LibraryType::Movie,
        )
        .expect("should parse");
        assert_eq!(result.title, "Movie");
        assert_eq!(result.year, Some(2010));
    }

    #[test]
    fn movie_purely_numeric_stem_returns_none() {
        let result = parse_filename(Path::new("/movies/12345.mkv"), &LibraryType::Movie);
        assert!(result.is_none());
    }

    #[test]
    fn movie_blade_runner_2049() {
        let result = parse_filename(
            Path::new("/movies/Blade Runner 2049 (2017).mp4"),
            &LibraryType::Movie,
        )
        .expect("should parse");
        assert_eq!(result.title, "Blade Runner 2049");
        assert_eq!(result.year, Some(2017));
    }

    #[test]
    fn movie_remastered_with_year() {
        let result = parse_filename(
            Path::new("/movies/Example.Title.1999.REMASTERED.mkv"),
            &LibraryType::Movie,
        )
        .expect("should parse");
        assert_eq!(result.title, "Example Title");
        assert_eq!(result.year, Some(1999));
    }

    #[test]
    fn tv_standard_sxxeyy() {
        let result = parse_filename(Path::new("/tv/Show Name S01E02.mkv"), &LibraryType::Tv)
            .expect("should parse");
        assert_eq!(result.title, "Show Name");
        assert_eq!(result.season, Some(1));
        assert_eq!(result.episodes, vec![2]);
    }

    #[test]
    fn tv_single_digit_season_parses() {
        // "S1E02" (one-digit season) is a common convention and must parse.
        let result = parse_filename(
            Path::new("/tv/Show Name/Show.Name.S1E02.720p.mkv"),
            &LibraryType::Tv,
        )
        .expect("should parse");
        assert_eq!(result.title, "Show Name");
        assert_eq!(result.season, Some(1));
        assert_eq!(result.episodes, vec![2]);
        // A plain "S1" with no episode marker (e.g. a season-pack folder name)
        // is not a match.
        assert!(
            parse_filename(
                Path::new("/tv/Show Name/Show Name S1.mkv"),
                &LibraryType::Tv
            )
            .is_none(),
            "S1 without an episode marker is not an SxxEyy match"
        );
    }

    #[test]
    fn tv_dotted_sxxeyy() {
        let result = parse_filename(
            Path::new("/tv/Show.Name.S01E02.1080p.mkv"),
            &LibraryType::Tv,
        )
        .expect("should parse");
        assert_eq!(result.title, "Show Name");
        assert_eq!(result.season, Some(1));
        assert_eq!(result.episodes, vec![2]);
    }

    #[test]
    fn tv_1x02_format() {
        let result = parse_filename(Path::new("/tv/Show.Name.1x02.mkv"), &LibraryType::Tv)
            .expect("should parse");
        assert_eq!(result.title, "Show Name");
        assert_eq!(result.season, Some(1));
        assert_eq!(result.episodes, vec![2]);
    }

    #[test]
    fn tv_multi_episode() {
        let result = parse_filename(Path::new("/tv/Show.Name.S01E02E03.mkv"), &LibraryType::Tv)
            .expect("should parse");
        assert_eq!(result.title, "Show Name");
        assert_eq!(result.season, Some(1));
        assert_eq!(result.episodes, vec![2, 3]);
    }

    #[test]
    fn tv_season_from_parent_dir() {
        let result = parse_filename(
            Path::new("/tv/Show Name/Season 2/s02e05.mkv"),
            &LibraryType::Tv,
        )
        .expect("should parse");
        assert_eq!(result.title, "Show Name");
        assert_eq!(result.season, Some(2));
        assert_eq!(result.episodes, vec![5]);
    }

    #[test]
    fn tv_season_parent_dir_s_dot_format() {
        let result = parse_filename(Path::new("/tv/Example Title/S.4/E01.mkv"), &LibraryType::Tv)
            .expect("should parse");
        assert_eq!(result.title, "Example Title");
        assert_eq!(result.season, Some(4));
        assert_eq!(result.episodes, vec![1]);
    }

    #[test]
    fn tv_season_parent_dir_season_no_space() {
        let result = parse_filename(
            Path::new("/tv/Example Title/Season03/E01.mkv"),
            &LibraryType::Tv,
        )
        .expect("should parse");
        assert_eq!(result.title, "Example Title");
        assert_eq!(result.season, Some(3));
        assert_eq!(result.episodes, vec![1]);
    }

    #[test]
    fn tv_season_parent_dir_season_dot() {
        let result = parse_filename(
            Path::new("/tv/Example Title/Season.1/E01.mkv"),
            &LibraryType::Tv,
        )
        .expect("should parse");
        assert_eq!(result.title, "Example Title");
        assert_eq!(result.season, Some(1));
        assert_eq!(result.episodes, vec![1]);
    }

    #[test]
    fn tv_season_parent_dir_season_underscore() {
        let result = parse_filename(
            Path::new("/tv/Example Title/Season_1/E01.mkv"),
            &LibraryType::Tv,
        )
        .expect("should parse");
        assert_eq!(result.title, "Example Title");
        assert_eq!(result.season, Some(1));
        assert_eq!(result.episodes, vec![1]);
    }

    #[test]
    fn tv_season_parent_dir_series() {
        let result = parse_filename(
            Path::new("/tv/Example Title/Series 1/E01.mkv"),
            &LibraryType::Tv,
        )
        .expect("should parse");
        assert_eq!(result.title, "Example Title");
        assert_eq!(result.season, Some(1));
        assert_eq!(result.episodes, vec![1]);
    }

    #[test]
    fn tv_season_parent_dir_s_with_suffix() {
        let result = parse_filename(
            Path::new("/tv/Example Title/s01 - The Beginning/E01.mkv"),
            &LibraryType::Tv,
        )
        .expect("should parse");
        assert_eq!(result.title, "Example Title");
        assert_eq!(result.season, Some(1));
        assert_eq!(result.episodes, vec![1]);
    }

    #[test]
    fn tv_season_parent_dir_specials_is_ignored() {
        // "Specials" has no numeric season, so it must not parse.
        let result = parse_filename(
            Path::new("/tv/Example Title/Specials/E01.mkv"),
            &LibraryType::Tv,
        );
        assert!(result.is_none());
    }

    #[test]
    fn tv_no_season_episode_returns_none() {
        let result = parse_filename(Path::new("/tv/SomeFile.mkv"), &LibraryType::Tv);
        assert!(result.is_none());
    }

    #[test]
    fn tv_1x02_with_dash_separator() {
        let result = parse_filename(
            Path::new("/tv/Show Name - 1x02 - Episode Title.mkv"),
            &LibraryType::Tv,
        )
        .expect("should parse");
        assert_eq!(result.title, "Show Name");
        assert_eq!(result.season, Some(1));
        assert_eq!(result.episodes, vec![2]);
    }

    #[test]
    fn music_artist_album_track_structure() {
        let result = parse_filename(
            Path::new("/music/Artist Name/Album Name/01 Track Name.mp3"),
            &LibraryType::Music,
        )
        .expect("should parse");
        assert_eq!(result.title, "Track Name");
        assert_eq!(result.track_number, Some(1));
        assert_eq!(result.album_hint.as_deref(), Some("Album Name"));
        assert_eq!(result.artist_hint.as_deref(), Some("Artist Name"));
    }

    #[test]
    fn music_artist_dash_album_track() {
        let result = parse_filename(
            Path::new("/music/Artist - Album/01 Title.flac"),
            &LibraryType::Music,
        )
        .expect("should parse");
        assert_eq!(result.title, "Title");
        assert_eq!(result.track_number, Some(1));
        assert_eq!(result.album_hint.as_deref(), Some("Album"));
        assert_eq!(result.artist_hint.as_deref(), Some("Artist"));
    }

    #[test]
    fn music_flat_structure_no_album() {
        let result = parse_filename(
            Path::new("/home/user/music/Artist - Track.mp3"),
            &LibraryType::Music,
        )
        .expect("should parse");
        assert_eq!(result.title, "Artist - Track");
        assert_eq!(result.track_number, None);
        assert_eq!(result.album_hint.as_deref(), Some("music"));
        assert_eq!(result.artist_hint.as_deref(), Some("user"));
    }

    #[test]
    fn music_no_track_number() {
        let result = parse_filename(
            Path::new("/music/Artist/Album/Track Name.mp3"),
            &LibraryType::Music,
        )
        .expect("should parse");
        assert_eq!(result.title, "Track Name");
        assert_eq!(result.track_number, None);
        assert_eq!(result.album_hint.as_deref(), Some("Album"));
        assert_eq!(result.artist_hint.as_deref(), Some("Artist"));
    }

    #[test]
    fn music_disc_track_format() {
        let result = parse_filename(
            Path::new("/music/Artist/Album/1-01 Track.flac"),
            &LibraryType::Music,
        )
        .expect("should parse");
        assert_eq!(result.title, "Track");
        assert_eq!(result.track_number, Some(1));
    }

    #[test]
    fn movie_no_extension_parses_as_title() {
        // With no extension `file_stem` returns the full filename, which the
        // movie parser treats as a valid title rather than a failure.
        let result = parse_filename(Path::new("/movies/JustAFile"), &LibraryType::Movie);
        assert!(result.is_some(), "files without extension are parseable");
        assert_eq!(result.unwrap().title, "JustAFile");
    }

    #[test]
    fn movie_year_from_parent_dir_parens() {
        // "film" doesn't overlap the long dir name, so use a stem sharing 4+
        // characters with it.
        let result = parse_filename(
            Path::new("/movies/No turning back, no surrender! (2009)/No turning back.mkv"),
            &LibraryType::Movie,
        )
        .expect("should parse");
        assert_eq!(result.year, Some(2009));
        assert_eq!(result.title, "No turning back");
    }

    #[test]
    fn movie_year_from_parent_dir_bare() {
        // File stem must overlap with "Example Title".
        let result = parse_filename(
            Path::new("/movies/Example Title 2010/Example Title.mkv"),
            &LibraryType::Movie,
        )
        .expect("should parse");
        assert_eq!(result.year, Some(2010));
    }

    #[test]
    fn movie_filename_year_takes_priority_over_dir() {
        // Filename has year → parent dir year is ignored.
        let result = parse_filename(
            Path::new("/movies/Old (1999)/Movie (2020).mkv"),
            &LibraryType::Movie,
        )
        .expect("should parse");
        assert_eq!(result.year, Some(2020), "filename year wins");
    }

    #[test]
    fn tv_year_from_show_directory() {
        // File stem must overlap with show dir "Example Title".
        let result = parse_filename(
            Path::new("/tv/Example Title (2008)/Season 1/Example.Title.S01E01.mkv"),
            &LibraryType::Tv,
        )
        .expect("should parse");
        assert_eq!(result.year, Some(2008));
        assert_eq!(result.title, "Example Title");
    }

    #[test]
    fn tv_year_from_show_directory_sxxeyy() {
        // SxxEyy files directly under the show dir — year from parent dir.
        let result = parse_filename(
            Path::new("/tv/Example Title (2013)/example_title.s01e01.mkv"),
            &LibraryType::Tv,
        )
        .expect("should parse");
        assert_eq!(result.year, Some(2013));
    }

    #[test]
    fn tv_no_year_in_dir_returns_none() {
        let result = parse_filename(
            Path::new("/tv/Example Title/Season 1/example_title.s01e01.mkv"),
            &LibraryType::Tv,
        )
        .expect("should parse");
        assert_eq!(result.year, None);
    }

    #[test]
    fn movie_generic_dir_rejected_no_overlap() {
        // "My Movies Collection (2000)" shares nothing with the file.
        let result = parse_filename(
            Path::new("/movies/My Movies Collection (2000)/random film.mkv"),
            &LibraryType::Movie,
        )
        .expect("should parse");
        assert_eq!(result.year, None, "generic dir year rejected");
    }

    #[test]
    fn tv_generic_dir_accepted_via_structural_context() {
        // The season dir is structural proof, so the year is accepted without
        // name overlap (standard media-server convention).
        let result = parse_filename(
            Path::new("/tv/My TV Collection (1999)/Season 1/E01.mkv"),
            &LibraryType::Tv,
        )
        .expect("should parse");
        assert_eq!(result.year, Some(1999), "structural context accepts year");
    }

    #[test]
    fn tv_standard_with_year_and_title() {
        let result = parse_filename(
            Path::new("/tv/Example Title (2008)/Season 01/Example Title - S01E01 - Pilot.mkv"),
            &LibraryType::Tv,
        )
        .expect("should parse");
        assert_eq!(result.title, "Example Title");
        assert_eq!(result.season, Some(1));
        assert_eq!(result.episodes, vec![1]);
        assert_eq!(result.year, Some(2008));
    }

    #[test]
    fn tv_multi_episode_dash_e() {
        // S01E01-E02 — dash between E-prefixed episodes.
        let result = parse_filename(
            Path::new("/tv/Example Title (2008)/Season 01/Example Title - S01E01-E02.mkv"),
            &LibraryType::Tv,
        )
        .expect("should parse");
        assert_eq!(result.episodes, vec![1, 2]);
    }

    #[test]
    fn tv_multi_episode_dash_no_e() {
        // S01E01-02 — dash with bare second episode number.
        let result = parse_filename(
            Path::new("/tv/Example Title (2008)/Season 01/Example Title - S01E01-02.mkv"),
            &LibraryType::Tv,
        )
        .expect("should parse");
        assert_eq!(result.episodes, vec![1, 2]);
    }

    #[test]
    fn tv_season_dir_numeric_stem_no_sxxeyy() {
        // "01 - Pilot.mkv" in season dir — structural context gives year.
        let result = parse_filename(
            Path::new("/tv/Example Title (2005)/Season 01/01 - Pilot.mkv"),
            &LibraryType::Tv,
        )
        .expect("should parse");
        assert_eq!(result.season, Some(1));
        assert_eq!(result.episodes, vec![1]);
        assert_eq!(result.title, "Example Title");
        // Year from grandparent — structural context validates relationship.
        assert_eq!(result.year, Some(2005));
    }

    /// A dot or dash between the season and episode markers ("S01.E01") must
    /// parse.
    #[test]
    fn tv_separated_sxxeyy_parses() {
        let result = parse_filename(
            Path::new("/tv/Show Name (2020)/Show.Name.S01.E01.720p.WEB.x264.mkv"),
            &LibraryType::Tv,
        )
        .expect("should parse");
        assert_eq!(result.title, "Show Name");
        assert_eq!(result.season, Some(1));
        assert_eq!(result.episodes, vec![1]);
    }

    /// Flat bare "E##" mirrors the "EP##" form.
    #[test]
    fn tv_flat_bare_e_prefix_parses() {
        let result = parse_filename(Path::new("/tv/Show/E01.Pilot.mkv"), &LibraryType::Tv)
            .expect("should parse");
        assert_eq!(result.title, "Show");
        assert_eq!(result.season, Some(1));
        assert_eq!(result.episodes, vec![1]);
    }

    /// "Elementary" must not be misread as episode "E" + number.
    #[test]
    fn tv_flat_e_prefix_without_digits_is_not_an_episode() {
        let result = parse_filename(Path::new("/tv/Show/Elementary.mkv"), &LibraryType::Tv);
        assert!(
            result.is_none(),
            "'Elementary' must not parse as an episode"
        );
    }

    #[test]
    fn tv_ep_prefix_in_season_dir() {
        let result = parse_filename(
            Path::new("/tv/Example Title (2005)/Season 03/Ep01 - Fun Run.mkv"),
            &LibraryType::Tv,
        )
        .expect("should parse");
        assert_eq!(result.season, Some(3));
        assert_eq!(result.episodes, vec![1]);
    }

    // Flat layouts with an episode-prefixed stem and no SxxEyy/season dir must
    // still yield a show and episode.
    #[test]
    fn tv_flat_ep_prefix_stem_parses_with_parent_show() {
        // EP01.Puss.Gets.the.Boot.1940.mkv flat under the show dir.
        let result = parse_filename(
            Path::new("/tv/Example Title/EP01.Puss.Gets.the.Boot.1940.mkv"),
            &LibraryType::Tv,
        )
        .expect("should parse");
        assert_eq!(result.title, "Example Title");
        assert_eq!(result.season, Some(1));
        assert_eq!(result.episodes, vec![1]);
    }

    #[test]
    fn tv_flat_numbered_dash_stem_parses_with_parent_show() {
        // "1 - Proof from the Holy Quran.MKV" — leading number + " - ".
        let result = parse_filename(
            Path::new("/tv/Example Title (2008)/1 - Proof from the Holy Quran.MKV"),
            &LibraryType::Tv,
        )
        .expect("should parse");
        assert_eq!(result.title, "Example Title");
        assert_eq!(result.year, Some(2008));
        assert_eq!(result.season, Some(1));
        assert_eq!(result.episodes, vec![1]);
    }

    #[test]
    fn tv_flat_two_digit_numbered_stem_parses() {
        let result = parse_filename(
            Path::new("/tv/Example Title (2008)/12 - Light up the darkness.MKV"),
            &LibraryType::Tv,
        )
        .expect("should parse");
        assert_eq!(result.episodes, vec![12]);
    }

    #[test]
    fn tv_flat_plain_numbered_title_is_not_an_episode() {
        // "Example Title": digits followed by a space are not an episode marker.
        let result = parse_filename(
            Path::new("/tv/Example Title/Example Title.mkv"),
            &LibraryType::Tv,
        );
        assert!(result.is_none(), "space-separated number must not parse");
    }

    #[test]
    fn movie_bare_year_is_parsed() {
        // "2012 (2009).mkv" would leave an all-digit title, which is rejected,
        // so use "The 2012" to exercise year extraction.
        let result = parse_filename(
            Path::new("/movies/The 2012 (2009).mkv"),
            &LibraryType::Movie,
        )
        .expect("should parse");
        assert_eq!(result.year, Some(2009));
        assert_eq!(result.title, "The 2012");
    }

    #[test]
    fn movie_all_digits_title_rejected() {
        let result = parse_filename(Path::new("/movies/2012.mkv"), &LibraryType::Movie);
        assert!(result.is_none(), "all-digit stem rejected");
    }

    #[test]
    fn tv_show_name_with_periods() {
        // The parser splits at the `SxxEyy` marker, so a dotted show name may
        // lose its dots; only a non-empty title is guaranteed.
        let result = parse_filename(Path::new("/tv/Example Title.S01E01.mkv"), &LibraryType::Tv)
            .expect("should parse");
        assert!(!result.title.is_empty(), "should have a title");
        assert_eq!(result.season, Some(1));
        assert_eq!(result.episodes, vec![1]);
    }

    use proptest::prelude::*;
    use proptest::test_runner::{Config, RngAlgorithm, TestRng, TestRunner};

    /// A fixed seed and a CI-sized case count, so a green run is reproducible.
    fn assert_property<S: Strategy>(
        strategy: S,
        check: impl Fn(S::Value) -> Result<(), TestCaseError>,
    ) {
        let config = Config {
            cases: 128,
            ..Config::default()
        };
        let rng = TestRng::deterministic_rng(RngAlgorithm::ChaCha);
        let mut runner = TestRunner::new_with_rng(config, rng);
        runner
            .run(&strategy, check)
            .expect("property must hold for every generated filename");
    }

    fn arbitrary_filename() -> impl Strategy<Value = String> {
        // Mostly random UTF-8 plus the pathological shapes that reach the parser
        // in production, so 128 cases cover the interesting edges.
        prop_oneof![
            4 => proptest::collection::vec(any::<char>(), 0..64).prop_map(String::from_iter),
            1 => proptest::sample::select(vec![
                String::new(),
                ".".to_owned(),
                "..".to_owned(),
                " - .mkv".to_owned(),
                "[YTS.MX]Movie.2010.1080p.mkv".to_owned(),
                "Bad.Boys.1995.1080p.BluRay.x264.AAC5.1-[YTS.MX].mp4".to_owned(),
                "Show.S01E02E03.1080p.mkv".to_owned(),
                "Show.S01.E02.mkv".to_owned(),
                "1x02 - Pilot.mkv".to_owned(),
                "Movie (19aé.mkv".to_owned(),
                "ß1E2.mkv".to_owned(),
                "😀.S01E01.🎬.mkv".to_owned(),
                "\u{0}\u{301}.mkv".to_owned(),
            ]),
        ]
    }

    /// Parsing must never panic on arbitrary UTF-8, and any returned title is the
    /// canonical search input, so it must already be trimmed and non-empty.
    #[test]
    fn arbitrary_filenames_never_panic_and_yield_canonical_titles() {
        assert_property(arbitrary_filename(), |name| {
            for library_type in [
                LibraryType::Movie,
                LibraryType::Tv,
                LibraryType::Music,
                LibraryType::Other,
            ] {
                let parsed = parse_filename(Path::new(&name), &library_type);
                if let Some(parsed) = parsed {
                    prop_assert!(
                        !parsed.title.is_empty(),
                        "parsed title must not be empty for {name:?} ({library_type:?})"
                    );
                    prop_assert_eq!(
                        parsed.title.as_str(),
                        parsed.title.trim(),
                        "parsed title must be canonical (trimmed) for {:?} ({:?})",
                        name,
                        library_type
                    );
                }
            }
            Ok(())
        });
    }

    /// Parsing is a pure function of the path and library type. `ParsedFilename`
    /// is an in-memory hint with neither `Display` nor serde, so determinism is
    /// the strongest property available.
    #[test]
    fn parsing_is_deterministic_for_arbitrary_paths() {
        assert_property(arbitrary_filename(), |name| {
            let path = Path::new(&name);
            for library_type in [LibraryType::Movie, LibraryType::Tv, LibraryType::Music] {
                let first = parse_filename(path, &library_type);
                let second = parse_filename(path, &library_type);
                prop_assert_eq!(first, second);
            }
            Ok(())
        });
    }

    /// Regression: a `(19` prefix followed by a multi-byte character made
    /// `extract_year` byte-slice through a UTF-8 code point.
    #[test]
    fn movie_year_probe_with_non_ascii_digit_slot_does_not_panic() {
        let parsed = parse_filename(Path::new("/movies/Movie (19aé.mkv"), &LibraryType::Movie);
        // No valid year — but parsing must survive and keep the title.
        assert!(parsed.is_none() || parsed.as_ref().is_some_and(|p| p.year.is_none()));
    }

    /// Regression: `try_sxxeyy` scans an uppercased copy but slices the original
    /// at that offset, and `ß` uppercases to two ASCII bytes.
    #[test]
    fn tv_marker_after_expanding_uppercase_does_not_panic() {
        let parsed = parse_filename(Path::new("/tv/ß1E2.mkv"), &LibraryType::Tv);
        assert!(parsed.is_none() || parsed.as_ref().is_some_and(|p| !p.title.is_empty()));
    }
}
