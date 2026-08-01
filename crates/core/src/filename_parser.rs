//! Media filename parser — extracts searchable queries from file paths.
//!
//! Given a media file path (e.g. `Example Title.2010.1080p.BluRay.x264-GROUP.mkv`),
//! produces a [`ParsedFilename`] with the extracted title, year, season/episode
//! numbers, and album/artist hints. This is the first step of the enrichment
//! pipeline — before any network call, the filename is parsed to build the
//! provider search query.

use crate::models::LibraryType;
use std::path::Path;

/// The parsed result of a media filename.
#[derive(Debug, Clone, PartialEq)]
pub struct ParsedFilename {
    /// The extracted title / show name, cleaned of artifacts.
    pub title: String,
    /// Release year, if extractable.
    pub year: Option<i64>,
    /// TV season number (None for movies/music).
    pub season: Option<i64>,
    /// TV episode numbers (None for movies/music; single-element vec
    /// for one episode, multi-element for multi-episode files).
    pub episodes: Vec<i64>,
    /// Album hint from path structure (None for movies/TV).
    pub album_hint: Option<String>,
    /// Artist hint from path structure.
    pub artist_hint: Option<String>,
    /// Track number, if extractable.
    pub track_number: Option<i64>,
}

/// Parse a media file path and extract a searchable query.
///
/// Returns `None` if the path contains no usable title information
/// (e.g. the file has no extension, or the stem is purely numeric).
pub fn parse_filename(path: &Path, library_type: &LibraryType) -> Option<ParsedFilename> {
    match library_type {
        LibraryType::Movie => parse_movie(path),
        LibraryType::Tv => parse_tv(path),
        LibraryType::Music => parse_music(path),
        LibraryType::Other => None,
    }
}

// ---------------------------------------------------------------------------
// Quality / encoding tokens stripped from filenames
// ---------------------------------------------------------------------------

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
];

/// Strip common release-group tags from the beginning of a stem.
/// Removes `[...]` brackets and anything before a `]` at the start.
fn strip_group_tags(stem: &str) -> String {
    let s = stem.trim();
    if s.starts_with('[') {
        if let Some(end) = s.find(']') {
            return s[end + 1..].trim().to_string();
        }
    }
    s.to_string()
}

/// Remove known quality/encoding tokens (case-insensitive) from a string.
fn strip_quality_tokens(input: &str) -> String {
    // Split on dots, dashes, spaces, and underscores to tokenize.
    let normalized = input.replace([' ', '-', '_'], ".");
    let tokens: Vec<&str> = normalized.split('.').filter(|t| !t.is_empty()).collect();

    // Rebuild: keep only tokens that are NOT quality tokens.
    let filtered: Vec<&str> = tokens
        .into_iter()
        .filter(|t| {
            let lower = t.to_lowercase();
            !QUALITY_TOKENS.iter().any(|qt| qt.to_lowercase() == lower)
        })
        .collect();

    strip_group_suffix(&filtered.join(" "))
}

/// Replace dots and underscores with spaces, collapse whitespace.
fn normalize_spaces(input: &str) -> String {
    let s = input.replace(['.', '_'], " ");
    let words: Vec<&str> = s.split_whitespace().collect();
    words.join(" ")
}

/// Extract a year from a string. Tries parenthesized first, then standalone.
/// Returns (remaining_string_with_year_removed, year_option).
fn extract_year(input: &str) -> (String, Option<i64>) {
    // Try parenthesized year: " (2010)"
    if let Some(start) = input.find(" (19") {
        let rest = &input[start..];
        if rest.len() >= 7 {
            let candidate = &rest[2..6];
            if let Ok(year) = candidate.parse::<i64>() {
                if (1900..=2099).contains(&year)
                    && rest.len() >= 6
                    && rest.as_bytes().get(6) == Some(&b')')
                {
                    let before = &input[..start];
                    let after = &input[start + 7..];
                    return (format!("{}{}", before.trim_end(), after), Some(year));
                }
            }
        }
    }
    if let Some(start) = input.find(" (20") {
        let rest = &input[start..];
        if rest.len() >= 7 {
            let candidate = &rest[2..6];
            if let Ok(year) = candidate.parse::<i64>() {
                if (1900..=2099).contains(&year)
                    && rest.len() >= 6
                    && rest.as_bytes().get(6) == Some(&b')')
                {
                    let before = &input[..start];
                    let after = &input[start + 7..];
                    return (format!("{}{}", before.trim_end(), after), Some(year));
                }
            }
        }
    }

    // Try standalone year surrounded by dots/spaces
    // Find a 4-digit number (19xx or 20xx) that appears as a token
    let tokens: Vec<&str> = input.split(&['.', ' ', '-', '_'][..]).collect();
    for (i, token) in tokens.iter().enumerate() {
        if let Ok(year) = token.parse::<i64>() {
            if (1900..=2099).contains(&year) {
                // Only accept if it's surrounded by separators (not embedded in a title)
                if i > 0 || i < tokens.len() - 1 {
                    let mut remaining = tokens.clone();
                    remaining.remove(i);
                    return (remaining.join(" "), Some(year));
                }
            }
        }
    }

    (input.to_string(), None)
}

/// Try to strip a trailing `-GroupName` from the stem.
fn strip_group_suffix(stem: &str) -> String {
    if let Some(pos) = stem.rfind('-') {
        let suffix = &stem[pos + 1..];
        // Group names are typically all-uppercase or mixed-case short strings
        if suffix.len() <= 15 && suffix.chars().all(|c| c.is_alphanumeric()) {
            return stem[..pos].trim().to_string();
        }
    }
    stem.to_string()
}

// ---------------------------------------------------------------------------
// Movie parsing
// ---------------------------------------------------------------------------

fn parse_movie(path: &Path) -> Option<ParsedFilename> {
    let stem = file_stem(path)?;
    if stem.is_empty() || stem.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }

    let cleaned = strip_group_tags(stem);
    let cleaned = strip_group_suffix(&cleaned);
    let cleaned = strip_quality_tokens(&cleaned);
    let cleaned = normalize_spaces(&cleaned);

    let (title, year) = extract_year(&cleaned);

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

// ---------------------------------------------------------------------------
// TV parsing
// ---------------------------------------------------------------------------

fn parse_tv(path: &Path) -> Option<ParsedFilename> {
    let stem = file_stem(path)?;
    if stem.is_empty() {
        return None;
    }

    let cleaned = strip_group_tags(stem);
    let cleaned = strip_quality_tokens(&cleaned);

    // Try SxxEyy pattern (case-insensitive)
    if let Some((title, season, episodes)) = try_sxxeyy(&cleaned) {
        let title = title.trim();
        let title = if title.is_empty() {
            // Derive show name from grandparent directory
            path.parent()
                .and_then(|p| p.parent())
                .and_then(|p| p.file_name())
                .and_then(|n| n.to_str())
                .unwrap_or("")
        } else {
            title
        };
        let title = normalize_spaces(title).trim().to_string();
        if title.is_empty() {
            return None;
        }
        return Some(ParsedFilename {
            title,
            year: None,
            season: Some(season),
            episodes,
            album_hint: None,
            artist_hint: None,
            track_number: None,
        });
    }

    // Try NxMM pattern (e.g. "1x02")
    if let Some((title, season, episodes)) = try_nxmm(&cleaned) {
        // Strip trailing separators from title
        let title = title.trim_end_matches(&[' ', '.', '-', '_'][..]);
        let title = normalize_spaces(title).trim().to_string();
        if title.is_empty() {
            return None;
        }
        return Some(ParsedFilename {
            title,
            year: None,
            season: Some(season),
            episodes,
            album_hint: None,
            artist_hint: None,
            track_number: None,
        });
    }

    // Try to get season from parent directory: "Season 2" or "Season 02"
    if let Some(parent) = path
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
    {
        if let Some(season) = parse_season_from_dir(parent) {
            // The stem is the episode title (no Sxx format found), try to extract episode number
            if let Some(ep) = extract_episode_from_stem(&cleaned) {
                let title = normalize_spaces(&cleaned)
                    .replace(&format!("{:02}", ep), "")
                    .replace(&format!("{}", ep), "")
                    .trim()
                    .to_string();
                let title = normalize_spaces(&title).trim().to_string();
                if title.is_empty() {
                    // Use parent's parent as show name
                    if let Some(show_name) = path
                        .parent()
                        .and_then(|p| p.parent())
                        .and_then(|p| p.file_name())
                        .and_then(|n| n.to_str())
                    {
                        return Some(ParsedFilename {
                            title: show_name.to_string(),
                            year: None,
                            season: Some(season),
                            episodes: vec![ep],
                            album_hint: None,
                            artist_hint: None,
                            track_number: None,
                        });
                    }
                    return None;
                }
                return Some(ParsedFilename {
                    title,
                    year: None,
                    season: Some(season),
                    episodes: vec![ep],
                    album_hint: None,
                    artist_hint: None,
                    track_number: None,
                });
            }
        }
    }

    None
}

/// Try to match the SxxEyy pattern (e.g. "Show.Name.S01E02" or "Show Name S01E02E03").
/// Returns (title_before_marker, season, episodes).
fn try_sxxeyy(input: &str) -> Option<(&str, i64, Vec<i64>)> {
    let upper = input.to_uppercase();
    // Find "S" followed by digits then "E" followed by digits
    let re_pattern = regex_find_se(&upper);
    if let Some((start, s_num, eps)) = re_pattern {
        let title = &input[..start].trim();
        return Some((title, s_num, eps));
    }
    None
}

/// Simple manual regex for SxxEyy (avoids adding regex dependency).
fn regex_find_se(input: &str) -> Option<(usize, i64, Vec<i64>)> {
    let bytes = input.as_bytes();
    for i in 0..bytes.len().saturating_sub(3) {
        // Match 'S' or 's' followed by digits
        if (bytes[i] == b'S' || bytes[i] == b's')
            && bytes[i + 1].is_ascii_digit()
            && bytes[i + 2].is_ascii_digit()
        {
            // Read season number
            let s_start = i + 1;
            let mut s_end = s_start;
            while s_end < bytes.len() && bytes[s_end].is_ascii_digit() {
                s_end += 1;
            }
            let s_num: i64 = input[s_start..s_end].parse().ok()?;

            // Expect 'E' or 'e' after season digits
            if s_end < bytes.len() && (bytes[s_end] == b'E' || bytes[s_end] == b'e') {
                let mut eps = Vec::new();
                let mut pos = s_end + 1;
                while pos < bytes.len() && bytes[pos].is_ascii_digit() {
                    let ep_start = pos;
                    while pos < bytes.len() && bytes[pos].is_ascii_digit() {
                        pos += 1;
                    }
                    if let Ok(ep) = input[ep_start..pos].parse::<i64>() {
                        eps.push(ep);
                    }
                    // Skip any non-digit non-'E'/'e' separator, then check for another 'E'/'e'
                    while pos < bytes.len()
                        && bytes[pos] != b'E'
                        && bytes[pos] != b'e'
                        && !bytes[pos].is_ascii_digit()
                    {
                        pos += 1;
                    }
                    if pos < bytes.len() && (bytes[pos] == b'E' || bytes[pos] == b'e') {
                        pos += 1; // skip the E, continue reading next episode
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

/// Try to match the NxMM pattern (e.g. "Show.Name.1x02").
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

/// Parse season number from a directory name like "Season 2" or "Season 02".
fn parse_season_from_dir(dir_name: &str) -> Option<i64> {
    let lower = dir_name.to_lowercase();
    if let Some(rest) = lower.strip_prefix("season ") {
        return rest.trim().parse::<i64>().ok();
    }
    if let Some(rest) = lower.strip_prefix('s') {
        return rest.trim().parse::<i64>().ok();
    }
    None
}

/// Try to extract an episode number from a stem (e.g. "02 - Episode Title" → 2).
fn extract_episode_from_stem(stem: &str) -> Option<i64> {
    let trimmed = stem.trim();
    // Try leading digits: "02" or "2 - Title"
    let digits_end = trimmed.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits_end > 0 && digits_end <= 3 {
        return trimmed[..digits_end].parse::<i64>().ok();
    }
    None
}

// ---------------------------------------------------------------------------
// Music parsing
// ---------------------------------------------------------------------------

fn parse_music(path: &Path) -> Option<ParsedFilename> {
    let stem = file_stem(path)?;
    if stem.is_empty() {
        return None;
    }

    let (cleaned, track_number) = extract_track_number(stem);

    // Try to extract album and artist from directory structure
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

/// Extract leading track number from a stem.
/// Handles: "01 Track Name" → track=1, "1-01 Track" → track=1
fn extract_track_number(stem: &str) -> (String, Option<i64>) {
    let trimmed = stem.trim();

    // Try "D-DD " prefix (disc-track format) first — more specific.
    if let Some(rest) = try_disc_track(trimmed) {
        return rest;
    }

    // Try "DD - " or "DD." or "DD " prefix
    if let Some(rest) = try_track_prefix(trimmed) {
        return rest;
    }

    (trimmed.to_string(), None)
}

fn try_track_prefix(input: &str) -> Option<(String, Option<i64>)> {
    let digits_end = input.chars().take_while(|c| c.is_ascii_digit()).count();
    if (1..=3).contains(&digits_end) {
        if let Ok(num) = input[..digits_end].parse::<i64>() {
            let after = input[digits_end..].trim();
            // Check for separator: space, dot, dash
            let after = after.trim_start_matches(&[' ', '.', '-', '_'][..]);
            return Some((after.to_string(), Some(num)));
        }
    }
    None
}

fn try_disc_track(input: &str) -> Option<(String, Option<i64>)> {
    // Pattern: "D-DD rest" where second number is the track
    let bytes = input.as_bytes();
    // Find first digit followed by '-' then digit
    for i in 0..bytes.len().saturating_sub(2) {
        if bytes[i].is_ascii_digit()
            && (i == 0 || !bytes[i - 1].is_ascii_digit())  // first digit of a number or start of string
            && bytes[i + 1] == b'-'
            && i + 2 < bytes.len()
            && bytes[i + 2].is_ascii_digit()
        {
            // Read disc number (skip it, it's not the track)
            let mut d = i;
            while d < bytes.len() && bytes[d].is_ascii_digit() {
                d += 1;
            }
            // Skip the dash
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

/// Extract album and artist hints from the directory structure.
fn extract_album_artist_hints(path: &Path) -> (Option<String>, Option<String>) {
    // Parent dir = album, grandparent = artist (common structure: Artist/Album/track.mp3)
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
        // Check if parent dir name contains " - " (Artist - Album format)
        if let Some(dash) = parent_name.find(" - ") {
            let artist = parent_name[..dash].trim().to_string();
            let album = parent_name[dash + 3..].trim().to_string();
            if !artist.is_empty() && !album.is_empty() {
                return (Some(album), Some(artist));
            }
        }

        // Parent is album, grandparent is artist
        if let Some(gp) = grandparent {
            return (Some(parent_name.to_string()), Some(gp.to_string()));
        }

        // Only parent available — use as album hint
        return (Some(parent_name.to_string()), None);
    }

    (None, None)
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// Extract the file stem (filename without extension).
fn file_stem(path: &Path) -> Option<&str> {
    path.file_stem().and_then(|s| s.to_str())
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    // ---- Movie parsing ----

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
        assert_eq!(result.title, "Example Title");
        assert_eq!(result.year, Some(2009));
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

    // ---- TV parsing ----

    #[test]
    fn tv_standard_sxxeyy() {
        let result = parse_filename(Path::new("/tv/Show Name S01E02.mkv"), &LibraryType::Tv)
            .expect("should parse");
        assert_eq!(result.title, "Show Name");
        assert_eq!(result.season, Some(1));
        assert_eq!(result.episodes, vec![2]);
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

    // ---- Music parsing ----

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
        // file_stem() returns the full filename when there's no extension
        // (e.g., "JustAFile" → stem = "JustAFile"). The movie parser
        // treats this as a valid title, not a failure.
        let result = parse_filename(Path::new("/movies/JustAFile"), &LibraryType::Movie);
        assert!(result.is_some(), "files without extension are parseable");
        assert_eq!(result.unwrap().title, "JustAFile");
    }
}
