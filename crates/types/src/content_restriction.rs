//! Content-rating severity mapping and the per-user restriction used by
//! query-layer enforcement. Ratings are stored as free text, so enforcement
//! needs an ordering; this module is its single source of truth, and SQL filters
//! are always built from [`allowed_ratings`] rather than a second copy.

/// Known content-rating strings and their severity levels (1 = mildest), mapping
/// both major US systems onto one scale. Ratings outside this table count as
/// exceeding any configured maximum: a parent's restriction hides what we cannot
/// interpret.
pub const RATING_LEVELS: &[(&str, u8)] = &[
    ("G", 1),
    ("TV-Y", 1),
    ("TV-Y7", 1),
    ("TV-G", 1),
    ("PG", 2),
    ("TV-PG", 2),
    ("PG-13", 3),
    ("TV-14", 3),
    ("R", 4),
    ("TV-MA", 4),
    ("NC-17", 5),
];

/// Severity level of a known rating string (case-insensitive), or `None` for
/// strings outside [`RATING_LEVELS`], which callers treat as blocked.
pub fn rating_level(rating: &str) -> Option<u8> {
    RATING_LEVELS
        .iter()
        .find(|(known, _)| known.eq_ignore_ascii_case(rating))
        .map(|(_, level)| *level)
}

/// Validate an admin-provided maximum rating, returning it trimmed. Empty or
/// unknown values are rejected so a write never silently disables enforcement.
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

/// Every known rating at or below `max_level` — the SQL allow-list. An unrated
/// item is visible; an unknown max level (0) yields an empty slice, excluding
/// every rated item.
pub fn allowed_ratings(max_level: u8) -> &'static [&'static str] {
    let idx = max_level.min(MAX_LEVEL) as usize;
    ALLOWED_BY_LEVEL[idx]
}

/// Allow-lists indexed by severity level: index `n` holds all ratings at or
/// below level `n`, and index 0 (unknown max) is empty.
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

/// Highest severity level, used to clamp lookups into [`ALLOWED_BY_LEVEL`].
const MAX_LEVEL: u8 = 5;

/// A user's content restriction: the max-allowed rating and its derived SQL
/// allow-list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContentRestriction {
    pub max_rating: String,
    pub max_level: u8,
    /// Known rating strings at or below `max_level` — the SQL allow-list.
    pub allowed_ratings: &'static [&'static str],
}

impl ContentRestriction {
    /// An unknown max rating (possible via direct DB tampering) yields an empty
    /// allow-list, so every rated item is excluded.
    pub fn from_max_rating(max_rating: &str) -> Self {
        let max_rating = max_rating.trim();
        let max_level = rating_level(max_rating).unwrap_or(0);
        Self {
            max_rating: max_rating.to_owned(),
            allowed_ratings: allowed_ratings(max_level),
            max_level,
        }
    }

    /// The effective restriction for a request: admins and users with no max
    /// rating are unrestricted, and an active PIN override lifts the restriction
    /// for that session only without changing the stored max rating.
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

    /// Whether an item with the given rating is viewable: unrated items pass, a
    /// known rating at or below the max passes, and anything else is blocked.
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
        assert!(restriction.allows(None));
        assert!(restriction.allows(Some("G")));
        assert!(restriction.allows(Some("TV-14")));
        assert!(!restriction.allows(Some("R")));
        assert!(!restriction.allows(Some("NC-17")));
        assert!(!restriction.allows(Some("FSK 16")));
        assert!(restriction.allows(Some("pg-13")));
    }

    #[test]
    fn allowed_ratings_returns_static_slice_not_heap_vec() {
        let a = allowed_ratings(3);
        let b = allowed_ratings(3);
        assert_eq!(a.as_ptr(), b.as_ptr());
    }
}
