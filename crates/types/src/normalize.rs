//! Name normalization shared by the write and scan paths.

/// Normalize a name to lowercase for case-insensitive matching.
pub fn normalize_name(s: &str) -> String {
    s.trim().to_lowercase()
}
