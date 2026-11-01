//! Name normalization shared by the write and scan paths.

/// Normalize a name to lowercase for case-insensitive matching.
pub fn normalize_name(s: &str) -> String {
    s.trim().to_lowercase()
}

/// Keep only a bounded `https://` URL — artwork renders in a browser, so a
/// non-https or absurd value is dropped rather than stored or emitted.
pub fn bounded_https_url(value: Option<&str>, max_chars: usize) -> Option<String> {
    let value = value?.trim();
    if value.is_empty() || value.chars().count() > max_chars {
        return None;
    }
    if !value
        .get(..8)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("https://"))
    {
        return None;
    }
    Some(value.to_owned())
}
