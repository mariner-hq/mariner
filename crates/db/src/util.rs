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

/// Re-exported so existing `mariner_db::normalize_genre_name` callers keep
/// working; the canonical implementation lives with the genre taxonomy.
pub use mariner_types::normalize_genre_name;
