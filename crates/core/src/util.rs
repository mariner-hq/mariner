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

/// Dynamic SSE progress-reporting interval — per-item for small batches,
/// throttled progressively for larger ones so the event channel stays
/// manageable without sacrificing perceived responsiveness.
///
/// | Items processed | Publish every |
/// |-----------------|---------------|
/// | 0–20            | 1             |
/// | 21–100          | 5             |
/// | 101–500         | 10            |
/// | 501+            | 25            |
pub fn progress_interval(processed: u64) -> u64 {
    match processed {
        0..=20 => 1,
        21..=100 => 5,
        101..=500 => 10,
        _ => 25,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_interval_tiers() {
        // Tier 1: every item (0–20)
        assert_eq!(progress_interval(0), 1);
        assert_eq!(progress_interval(1), 1);
        assert_eq!(progress_interval(20), 1);

        // Tier 2: every 5 items (21–100)
        assert_eq!(progress_interval(21), 5);
        assert_eq!(progress_interval(50), 5);
        assert_eq!(progress_interval(100), 5);

        // Tier 3: every 10 items (101–500)
        assert_eq!(progress_interval(101), 10);
        assert_eq!(progress_interval(250), 10);
        assert_eq!(progress_interval(500), 10);

        // Tier 4: every 25 items (501+)
        assert_eq!(progress_interval(501), 25);
        assert_eq!(progress_interval(10_000), 25);
    }

    #[test]
    fn progress_interval_monotonically_increases() {
        let mut prev = progress_interval(0);
        for tp in 1..=10_000 {
            let cur = progress_interval(tp);
            assert!(cur >= prev, "tier regressed at tp={tp}: {prev} → {cur}");
            prev = cur;
        }
    }
}
