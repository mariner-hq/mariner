//! Shared utility helpers used across the `mariner-core` crate.
//!
//! This module is intentionally free of domain-specific logic — it provides
//! small, reusable functions that multiple modules need, avoiding duplication.

use crate::models::ModelError;
use std::path::Path;

/// Best-effort page-cache eviction for a file whose contents were just read
/// in one pass (trickplay sprite decode, ffprobe probing).
///
/// cgroup memory accounting charges file-backed pages to the container that
/// read them, and the kernel keeps them until memory pressure arrives. A
/// full-library trickplay pass decodes whole video files end-to-end, so
/// without this the container shows as holding gigabytes of "memory" long
/// after the work finished — reclaimable, but indistinguishable from a leak
/// in `docker stats`/Grafana (this was a real production complaint: 3.58 GiB
/// idle, 16 h after a scan, of which 3.38 GiB was `file` cache and 144 MiB
/// was anonymous). Dropping the pages after a one-shot bulk read keeps the
/// idle footprint honest.
///
/// `posix_fadvise(POSIX_FADV_DONTNEED)` is a hint: a failure to open or
/// advise is logged at debug and ignored — never an error the caller must
/// handle. Playback reads (direct play / HLS) deliberately do NOT call this —
/// the cache is useful there (seek + repeat watch of recent items).
#[cfg(unix)]
pub fn drop_file_page_cache(path: &Path) {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;

    let file = match std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_CLOEXEC)
        .open(path)
    {
        Ok(f) => f,
        Err(e) => {
            tracing::debug!(
                path = %path.display(),
                error = %e,
                "page-cache drop skipped (unopenable)"
            );
            return;
        }
    };
    // SAFETY: the fd is valid for the duration of the call; posix_fadvise is
    // async-signal-safe and never blocks on I/O. len 0 = advise the whole file.
    let rc = unsafe { libc::posix_fadvise(file.as_raw_fd(), 0, 0, libc::POSIX_FADV_DONTNEED) };
    if rc != 0 {
        tracing::debug!(
            path = %path.display(),
            errno = rc,
            "page-cache drop failed (filesystem may not support fadvise)"
        );
    }
}

/// Non-Unix builds have no page-cache control — no-op.
#[cfg(not(unix))]
pub fn drop_file_page_cache(_path: &Path) {}

/// Best-effort page-cache drop for every file under `dir` (Fix B): the HLS
/// session's segment files' pages stay counted against the container until the
/// dir is unlinked, so drop them at teardown right before `remove_dir_all`.
/// The walk is async (`tokio::fs`, ADR-016); the per-file fadvise is
/// async-signal-safe and never blocks. Missing dirs and read errors are
/// ignored — best-effort by design.
pub async fn drop_dir_page_cache(dir: &Path) {
    let Ok(mut entries) = tokio::fs::read_dir(dir).await else {
        return;
    };
    loop {
        match entries.next_entry().await {
            Ok(Some(entry)) => {
                if entry
                    .file_type()
                    .await
                    .map(|t| t.is_file())
                    .unwrap_or(false)
                {
                    drop_file_page_cache(&entry.path());
                }
            }
            Ok(None) => break,
            Err(_) => break,
        }
    }
}

/// Truncate a string to at most `max_chars` characters on a UTF-8 char
/// boundary (so multi-byte characters are never split). Used to cap unbounded
/// user input (e.g. metadata-search queries) and to keep log fields bounded.
pub fn truncate_chars(s: &str, max_chars: usize) -> &str {
    match s.char_indices().nth(max_chars) {
        Some((idx, _)) => &s[..idx],
        None => s,
    }
}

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

/// Parse an ISO-8601 date/datetime into Unix epoch seconds (UTC), for the
/// INTEGER date columns that the enrichment write path stores (migration
/// `20260824000002`: "ISO->epoch handled by write").
///
/// Accepts `YYYY-MM-DD` (midnight UTC), `YYYY-MM-DD HH:MM:SS`, and RFC 3339
/// (`...T...Z` / `...T...+00:00`) forms, matching what TMDb (`air_date`,
/// `published_at`) and TVDb (`firstAired`, `airDate`) emit. Lenient: any
/// unparsable input yields `None` — the columns are nullable and a bad
/// provider date must never fail a write. Implemented dependency-free via the
/// days-from-civil algorithm (Howard Hinnant), mirroring
/// [`format_utc_timestamp`]'s civil-from-days.
pub fn iso_date_to_epoch(value: Option<&str>) -> Option<i64> {
    let v = value?.trim();
    if v.is_empty() {
        return None;
    }
    // Split an optional time suffix on the RFC 3339 `T` or a space; strip a
    // trailing `Z` (treated as UTC).
    let (date, time) = match v.split_once('T').or_else(|| v.split_once(' ')) {
        Some((d, t)) => (d, t.trim_end_matches('Z')),
        None => (v, ""),
    };
    let parts: Vec<i64> = date
        .split('-')
        .map(|p| p.parse::<i64>().ok())
        .collect::<Option<Vec<_>>>()?;
    let [y, m, d] = parts.as_slice() else {
        return None;
    };
    if !(1..=12).contains(m) || !(1..=31).contains(d) {
        return None;
    }
    let mut h = 0i64;
    let mut min = 0i64;
    let mut s = 0i64;
    if !time.is_empty() {
        // Drop fractional seconds (`.000`) and any `+HH:MM` offset suffix on
        // the seconds part — providers emit UTC, so an offset is treated as
        // UTC for this lenient parse.
        let time_parts: Vec<i64> = time
            .split(':')
            .map(|p| {
                p.split(['.', '+'])
                    .next()
                    .and_then(|s| s.parse::<i64>().ok())
            })
            .collect::<Option<Vec<_>>>()?;
        h = *time_parts.first()?;
        min = time_parts.get(1).copied().unwrap_or(0);
        s = time_parts.get(2).copied().unwrap_or(0);
    }

    // Days-from-civil (proleptic Gregorian; negative years handled via the
    // era arithmetic, same as `format_utc_timestamp`).
    let (y, m) = if *m <= 2 { (*y - 1, *m + 12) } else { (*y, *m) };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400; // [0, 399]
    let doy = (153 * (m - 3) + 2) / 5 + d - 1; // [0, 365]
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy; // [0, 146096]
    let days = era * 146_097 + doe - 719_468; // days since 1970-01-01

    Some(days * 86_400 + h * 3_600 + min * 60 + s)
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
    fn drop_file_page_cache_is_lenient_on_missing_file() {
        // Must never panic or propagate an error for a path that doesn't exist
        // — it's a best-effort hint on a one-shot bulk read.
        drop_file_page_cache(Path::new("/nonexistent/mariner-fadvise-test"));
    }

    #[cfg(unix)]
    #[test]
    fn drop_file_page_cache_accepts_existing_file() {
        // Read a real file (populating the page cache), then drop — the call
        // must succeed without error. The syscall semantics themselves are
        // kernel-guaranteed; this guards the open/advise plumbing.
        let path = std::env::temp_dir().join(format!(
            "mariner-fadvise-test-{}-{}",
            std::process::id(),
            std::thread::current()
                .name()
                .unwrap_or("t")
                .replace(':', "-")
        ));
        std::fs::write(&path, vec![0u8; 4096]).expect("write fixture");
        let _ = std::fs::read(&path).expect("read fixture");
        drop_file_page_cache(&path);
        let _ = std::fs::remove_file(&path);
    }

    #[tokio::test]
    async fn drop_dir_page_cache_walks_files_and_is_lenient() {
        // Fix B: the HLS session teardown walks the dir and drops each
        // segment's pages — must never panic or propagate for real dirs,
        // missing dirs, or non-dir paths.
        let tmp = tempfile::tempdir().expect("tempdir");
        let dir = tmp.path().join("segments");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("segment_000.ts"), b"x").unwrap();
        std::fs::write(dir.join("master.m3u8"), b"y").unwrap();

        drop_dir_page_cache(&dir).await;

        // Missing dir and a file path (not a dir) are best-effort no-ops.
        drop_dir_page_cache(&tmp.path().join("gone")).await;
        drop_dir_page_cache(&dir.join("segment_000.ts")).await;
    }

    #[test]
    fn iso_date_to_epoch_known_values() {
        // Round-trips with format_utc_timestamp for date-only strings.
        assert_eq!(iso_date_to_epoch(Some("1970-01-01")), Some(0));
        assert_eq!(iso_date_to_epoch(Some("2000-02-29")), Some(951_782_400));
        // RFC 3339 / space-separated datetime forms (TVDb emits
        // "YYYY-MM-DD HH:MM:SS", TMDb emits "YYYY-MM-DDTHH:MM:SS.000Z").
        assert_eq!(
            iso_date_to_epoch(Some("2026-07-17 00:14:56")),
            Some(1_784_247_296)
        );
        assert_eq!(
            iso_date_to_epoch(Some("2026-07-17T00:14:56.000Z")),
            Some(1_784_247_296)
        );
        // Lenient on garbage / empty.
        assert_eq!(iso_date_to_epoch(None), None);
        assert_eq!(iso_date_to_epoch(Some("")), None);
        assert_eq!(iso_date_to_epoch(Some("not-a-date")), None);
        assert_eq!(iso_date_to_epoch(Some("2026-13-01")), None);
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
