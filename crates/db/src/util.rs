//! Database-layer helpers shared by models and the write actor.

use crate::models::ModelError;

/// Return the current Unix time in seconds.
///
/// Returns `ModelError::DatabaseError` if the system clock is before the Unix
/// epoch. On any modern system this is effectively infallible, but we return a
/// `Result` so callers in `core` don't need `.unwrap()` / `.expect()`.
pub fn now_secs() -> Result<i64, ModelError> {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .map_err(|e| ModelError::DatabaseError(format!("system clock error: {e}")))
}

/// Normalize a genre name for cross-provider identity: lowercase, then
/// collapse every non-alphanumeric run to a single space, then trim.
/// "Science Fiction" and "Science-Fiction" both normalize to
/// "science fiction" — TMDb and TVDb spell the same genre differently.
///
/// Shared by the genre write path (id-first reconcile falls back to a
/// normalized-name match, ADR-067) and smart-playlist genre rules (values are
/// normalized at create time and resolved to genre ids by the same function at
/// evaluation), so both sides always agree on what "the same genre" means.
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
