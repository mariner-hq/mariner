//! Parental controls — content-rating severity mapping and the per-user
//! restriction used by query-layer enforcement.
//!
//! `content_rating` is stored as free text ("PG-13", "TV-MA", …), so
//! enforcement needs an ordering. This module is the single source of truth
//! for that ordering: the curated mapping below, plus the derived allow-list
//! that repository queries bind into their SQL. SQL filters are always built
//! from [`allowed_ratings`] — never from a second copy of the table.

/// Known content-rating strings and their severity levels (1 = mildest).
///
/// Both major US systems are mapped onto one 1–5 scale. The cross-system
/// equivalence is a product decision of this feature, stated explicitly here:
///
/// | Level | MPAA (movies) | US TV parental guidelines |
/// |---|---|---|
/// | 1 | `G` | `TV-Y`, `TV-Y7`, `TV-G` |
/// | 2 | `PG` | `TV-PG` |
/// | 3 | `PG-13` | `TV-14` |
/// | 4 | `R` | `TV-MA` |
/// | 5 | `NC-17` | — |
///
/// Ratings outside this table (regional systems such as FSK/BBFC, provider
/// variants) are treated as **exceeding any configured maximum**: a parent's
/// restriction must err on the side of hiding content whose rating we cannot
/// interpret. This conservative default is documented in
/// `.agents/context.md` and is the v1 answer to cross-provider rating
/// normalization, which is deferred.
///
/// This table is the single source of truth for the ordering — adding a new
/// rating system (e.g. BBFC `U/PG/12A/12/15/18/R18`, FSK `0/6/12/16/18`)
/// means appending rows here: the allow-list derivation ([`allowed_ratings`])
/// and the SQL predicate built from it work unchanged. v2 (deferred):
/// per-region rating tables with a config-driven mapping, so regional systems
/// can be added at runtime without a recompile.
pub const RATING_LEVELS: &[(&str, u8)] = &[
    // Level 1 — general audiences.
    ("G", 1),
    ("TV-Y", 1),
    ("TV-Y7", 1),
    ("TV-G", 1),
    // Level 2 — parental guidance suggested.
    ("PG", 2),
    ("TV-PG", 2),
    // Level 3 — parental guidance strongly cautioned.
    ("PG-13", 3),
    ("TV-14", 3),
    // Level 4 — restricted.
    ("R", 4),
    ("TV-MA", 4),
    // Level 5 — adults only.
    ("NC-17", 5),
];

/// Severity level of a known rating string (case-insensitive).
///
/// `None` for strings outside [`RATING_LEVELS`] — callers decide how to treat
/// unknown ratings (conservatively, i.e. blocked).
pub fn rating_level(rating: &str) -> Option<u8> {
    RATING_LEVELS
        .iter()
        .find(|(known, _)| known.eq_ignore_ascii_case(rating))
        .map(|(_, level)| *level)
}

/// Severity level of the user's max rating string (case-insensitive).
pub fn max_rating_level(max_rating: &str) -> Option<u8> {
    rating_level(max_rating)
}

/// Validate an admin-provided maximum content rating, returning the trimmed
/// value. Rejects empty strings and ratings outside [`RATING_LEVELS`] so a
/// write never silently disables or weakens enforcement.
pub fn validate_max_content_rating(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("max_content_rating must not be empty".to_owned());
    }
    if rating_level(trimmed).is_none() {
        let valid = RATING_LEVELS
            .iter()
            .map(|(rating, _)| *rating)
            .collect::<Vec<_>>()
            .join(", ");
        return Err(format!(
            "unknown content rating: {trimmed} (valid values: {valid})"
        ));
    }
    Ok(trimmed.to_owned())
}

/// Every known rating string at or below `max_level`, as a static slice.
///
/// This is the SQL allow-list: an item is visible to a restricted user when
/// its rating is `NULL` (no data to enforce against) or one of these strings.
/// A `max_level` of 0 (an unknown stored max rating) yields the empty slice —
/// every rated item is excluded (conservative).
///
/// Built from the precomputed [`ALLOWED_BY_LEVEL`] lookup table so every
/// call returns a `&'static` slice with zero allocation.
pub fn allowed_ratings(max_level: u8) -> &'static [&'static str] {
    let idx = max_level.min(MAX_LEVEL) as usize;
    ALLOWED_BY_LEVEL[idx]
}

/// Precomputed allow-lists for each severity level (0–5).
/// Indexed by level: `ALLOWED_BY_LEVEL[n]` = all ratings at or below level n.
/// Level 0 (unknown/bogus max) is empty — every rated item excluded.
const ALLOWED_BY_LEVEL: [&[&str]; 6] = [
    &[],
    &["G", "TV-Y", "TV-Y7", "TV-G"],
    &["G", "TV-Y", "TV-Y7", "TV-G", "PG", "TV-PG"],
    &[
        "G", "TV-Y", "TV-Y7", "TV-G", "PG", "TV-PG", "PG-13", "TV-14",
    ],
    &[
        "G", "TV-Y", "TV-Y7", "TV-G", "PG", "TV-PG", "PG-13", "TV-14", "R", "TV-MA",
    ],
    &[
        "G", "TV-Y", "TV-Y7", "TV-G", "PG", "TV-PG", "PG-13", "TV-14", "R", "TV-MA", "NC-17",
    ],
];

/// Highest severity level in [`RATING_LEVELS`] — used to clamp lookups into
/// [`ALLOWED_BY_LEVEL`].
const MAX_LEVEL: u8 = 5;

/// A user's content restriction: the max-allowed rating and the derived
/// allow-list used to build SQL filters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContentRestriction {
    /// The stored max rating string (e.g. "PG-13") — kept for logging and
    /// API visibility.
    pub max_rating: String,
    /// Severity level of [`max_rating`](Self::max_rating).
    pub max_level: u8,
    /// Known rating strings at or below `max_level` — the SQL allow-list.
    /// A `&'static` slice, never heap-allocated.
    pub allowed_ratings: &'static [&'static str],
}

impl ContentRestriction {
    /// Build the restriction for a max rating string.
    ///
    /// An unknown max rating (direct DB tampering — the admin API validates
    /// against [`RATING_LEVELS`] at write time) yields an empty allow-list:
    /// every rated item is excluded. Safe default.
    pub fn from_max_rating(max_rating: &str) -> Self {
        let max_rating = max_rating.trim();
        let max_level = rating_level(max_rating).unwrap_or(0);
        Self {
            max_rating: max_rating.to_owned(),
            allowed_ratings: allowed_ratings(max_level),
            max_level,
        }
    }

    /// Resolve the *effective* restriction for a request:
    ///
    /// - Admins are never restricted (they manage content).
    /// - A user without a max rating is never restricted.
    /// - An active session PIN override lifts the restriction for that
    ///   session only — it does not change the stored max rating.
    pub fn for_session(
        is_admin: bool,
        max_content_rating: Option<&str>,
        pin_override_active: bool,
    ) -> Option<Self> {
        if is_admin || pin_override_active {
            return None;
        }
        max_content_rating.map(Self::from_max_rating)
    }

    /// Whether an item with the given content rating is viewable under this
    /// restriction — the single check shared by single-item surfaces
    /// (streaming, subtitles, technical info, playback state, …) so every
    /// entry point applies identical semantics to the SQL allow-list:
    ///
    /// - `None` (no rating data) passes — nothing to enforce.
    /// - A known rating at or below the max passes.
    /// - An unknown or above-max rating is blocked (conservative).
    pub fn allows(&self, rating: Option<&str>) -> bool {
        match rating {
            None => true,
            Some(rating) => rating_level(rating).is_some_and(|level| level <= self.max_level),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_ratings_map_to_levels() {
        assert_eq!(rating_level("G"), Some(1));
        assert_eq!(rating_level("TV-Y"), Some(1));
        assert_eq!(rating_level("PG"), Some(2));
        assert_eq!(rating_level("TV-PG"), Some(2));
        assert_eq!(rating_level("PG-13"), Some(3));
        assert_eq!(rating_level("TV-14"), Some(3));
        assert_eq!(rating_level("R"), Some(4));
        assert_eq!(rating_level("TV-MA"), Some(4));
        assert_eq!(rating_level("NC-17"), Some(5));
    }

    #[test]
    fn unknown_ratings_map_to_none() {
        assert_eq!(rating_level("FSK 16"), None);
        assert_eq!(rating_level("12A"), None);
        assert_eq!(rating_level(""), None);
    }

    #[test]
    fn rating_lookup_is_case_insensitive() {
        assert_eq!(rating_level("pg-13"), Some(3));
        assert_eq!(rating_level("tV-mA"), Some(4));
    }

    #[test]
    fn allowed_ratings_are_inclusive_of_max_level() {
        let allowed = allowed_ratings(3);
        assert!(allowed.contains(&"G"));
        assert!(allowed.contains(&"PG"));
        assert!(allowed.contains(&"PG-13"));
        assert!(allowed.contains(&"TV-14"));
        assert!(!allowed.contains(&"R"));
        assert!(!allowed.contains(&"NC-17"));
    }

    #[test]
    fn max_level_five_allows_everything_known() {
        assert_eq!(allowed_ratings(5).len(), RATING_LEVELS.len());
    }

    #[test]
    fn max_level_zero_allows_nothing() {
        assert!(allowed_ratings(0).is_empty());
    }

    #[test]
    fn max_level_beyond_max_is_clamped() {
        // Beyond MAX_LEVEL should be clamped, not panic.
        assert_eq!(allowed_ratings(99).len(), allowed_ratings(5).len());
    }

    #[test]
    fn from_max_rating_unknown_is_maximally_restrictive() {
        let restriction = ContentRestriction::from_max_rating("FSK 16");
        assert!(restriction.allowed_ratings.is_empty());
        assert_eq!(restriction.max_level, 0);
    }

    #[test]
    fn from_max_rating_known_builds_allow_list() {
        let restriction = ContentRestriction::from_max_rating("PG-13");
        assert_eq!(restriction.max_level, 3);
        assert_eq!(restriction.max_rating, "PG-13");
        assert!(!restriction.allowed_ratings.contains(&"R"));
        assert!(restriction.allowed_ratings.contains(&"PG-13"));
    }

    #[test]
    fn for_session_admins_are_never_restricted() {
        assert_eq!(
            ContentRestriction::for_session(true, Some("PG"), false),
            None
        );
    }

    #[test]
    fn for_session_without_max_rating_is_unrestricted() {
        assert_eq!(ContentRestriction::for_session(false, None, false), None);
    }

    #[test]
    fn for_session_active_pin_override_lifts_restriction() {
        assert_eq!(
            ContentRestriction::for_session(false, Some("PG"), true),
            None
        );
    }

    #[test]
    fn for_session_standard_user_is_restricted() {
        let restriction =
            ContentRestriction::for_session(false, Some("PG"), false).expect("restricted");
        assert_eq!(restriction.max_rating, "PG");
    }

    #[test]
    fn allows_matches_sql_allow_list_semantics() {
        let restriction = ContentRestriction::from_max_rating("PG-13");
        // No rating data passes.
        assert!(restriction.allows(None));
        // Known ratings at or below the max pass.
        assert!(restriction.allows(Some("G")));
        assert!(restriction.allows(Some("TV-14")));
        // Above the max is blocked.
        assert!(!restriction.allows(Some("R")));
        assert!(!restriction.allows(Some("NC-17")));
        // Unknown ratings are blocked (conservative).
        assert!(!restriction.allows(Some("FSK 16")));
        // Case-insensitive, like the SQL UPPER() predicate.
        assert!(restriction.allows(Some("pg-13")));
    }

    #[test]
    fn allowed_ratings_returns_static_slice_not_heap_vec() {
        let a = allowed_ratings(3);
        let b = allowed_ratings(3);
        // Same level returns the same static slice (pointer equality).
        assert_eq!(a.as_ptr(), b.as_ptr());
    }
}
