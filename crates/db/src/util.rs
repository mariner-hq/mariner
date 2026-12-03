//! Database-layer helpers shared by models and the write actor.

use crate::models::ModelError;

/// Returns a `Result` rather than panicking so callers in `core` need no
/// `.unwrap`; it only fails if the system clock is before the Unix epoch.
pub fn now_secs() -> Result<i64, ModelError> {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .map_err(|e| ModelError::DatabaseError(format!("system clock error: {e}")))
}

/// Lowercase, collapse each non-alphanumeric run to one space, then trim — so
/// "Science Fiction" and "Science-Fiction" match. Shared by the genre write path
/// and smart-playlist genre rules, so both agree on what "the same genre" means.
pub fn normalize_genre_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut pending_space = false;
    for ch in name.chars().flat_map(char::to_lowercase) {
        if ch.is_alphanumeric() {
            if pending_space && !out.is_empty() {
                out.push(' ');
            }
            pending_space = false;
            out.push(ch);
        } else {
            pending_space = true;
        }
    }
    out
}
