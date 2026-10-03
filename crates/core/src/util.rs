//! Shared utility helpers used across the `mariner-core` crate.
//!
//! This module is intentionally free of domain-specific logic — it provides
//! small, reusable functions that multiple modules need, avoiding duplication.

use crate::models::ModelError;

pub use mariner_types::{iso_date_to_epoch, truncate_chars};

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

/// Format a Unix timestamp as a UTC `YYYY-MM-DD_HH-MM-SS` string.
///
/// Used for human-readable backup file names (`SERVER_NAME_DATE_TIME_mariner_backup.db`).
/// Implemented dependency-free via the civil-from-days algorithm (Howard
/// Hinnant's `civil_from_days`) — no chrono/time dependency in core.
/// Pre-epoch timestamps clamp to the epoch.
pub fn format_utc_timestamp(secs: i64) -> String {
    let secs = secs.max(0);
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (hour, minute, second) = (rem / 3600, (rem % 3600) / 60, rem % 60);

    // Civil-from-days: convert days since 1970-01-01 to (y, m, d) in the
    // proleptic Gregorian calendar.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097); // [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365; // [0, 399]
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let d = doy - (153 * mp + 2) / 5 + 1; // [1, 31]
    let m = if mp < 10 { mp + 3 } else { mp - 9 }; // [1, 12]
    let y = if m <= 2 { y + 1 } else { y }; // [0, ...]

    format!("{y:04}-{m:02}-{d:02}_{hour:02}-{minute:02}-{second:02}")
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

/// A stable, dependency-free 64-bit hash (FNV-1a) for strings — used for
/// the marker-analysis episode-set fingerprint (D-7): deterministic across
/// processes and versions, unlike `DefaultHasher` (which salts per-process).
pub fn stable_hash(input: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in input.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100_0000_01b3);
    }
    format!("{hash:016x}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_genre_name_collapses_case_and_punctuation() {
        // The cross-provider pair that motivated normalized matching: TMDb
        // "Science Fiction" vs TVDb "Science-Fiction" must land on one form.
        assert_eq!(normalize_genre_name("Science Fiction"), "science fiction");
        assert_eq!(normalize_genre_name("Science-Fiction"), "science fiction");
        assert_eq!(
            normalize_genre_name("  ACTION & ADVENTURE "),
            "action adventure"
        );
        assert_eq!(normalize_genre_name("Sci-Fi & Fantasy"), "sci fi fantasy");
        assert_eq!(normalize_genre_name("Crime"), "crime");
        assert_eq!(normalize_genre_name(""), "");
        assert_eq!(normalize_genre_name("---"), "");
        // Unicode-aware case folding (İ → i + combining dot is fine).
        assert_eq!(normalize_genre_name("Dramă"), "dramă");
    }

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
    fn format_utc_timestamp_known_values() {
        // 1970-01-01T00:00:00Z
        assert_eq!(format_utc_timestamp(0), "1970-01-01_00-00-00");
        // 2026-07-17T00:14:56Z
        assert_eq!(format_utc_timestamp(1_784_247_296), "2026-07-17_00-14-56");
        // 2000-02-29T00:00:00Z — leap day.
        assert_eq!(format_utc_timestamp(951_782_400), "2000-02-29_00-00-00");
        // Pre-epoch clamps to the epoch.
        assert_eq!(format_utc_timestamp(-5), "1970-01-01_00-00-00");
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
