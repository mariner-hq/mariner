//! Small pure helpers shared across crates.

/// Truncate a string to at most `max_chars` characters on a UTF-8 char
/// boundary (so multi-byte characters are never split). Used to cap unbounded
/// user input (e.g. metadata-search queries) and to keep log fields bounded.
pub fn truncate_chars(s: &str, max_chars: usize) -> &str {
    match s.char_indices().nth(max_chars) {
        Some((idx, _)) => &s[..idx],
        None => s,
    }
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

#[cfg(test)]
mod tests {
    use super::*;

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
}
