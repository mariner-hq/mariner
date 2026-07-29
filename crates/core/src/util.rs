//! Shared utility helpers used across the `mariner-core` crate.
//!
//! This module is intentionally free of domain-specific logic — it provides
//! small, reusable functions that multiple modules need, avoiding duplication.

use crate::models::ModelError;

/// Return the current Unix time in seconds.
///
/// Returns `ModelError::DatabaseError` if the system clock is before the Unix
/// epoch. On any modern system this is effectively infallible, but we return a
/// `Result` so callers in `core` don't need `.unwrap()` / `.expect()` (ADR-006).
pub fn now_secs() -> Result<i64, ModelError> {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .map_err(|e| ModelError::DatabaseError(format!("system clock error: {e}")))
}
