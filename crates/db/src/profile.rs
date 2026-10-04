//! Stored profile-kind parsing (database write/read path).

use mariner_types::ProfileKind;

/// Parse a stored kind token, logging when the stored value is unrecognised
/// and falling back to `standard`. Stored tokens are written only through
/// [`ProfileKind::as_str`], so an unknown value is corruption that should be
/// surfaced rather than silently swallowed.
pub fn parse_stored_kind(value: &str) -> ProfileKind {
    match ProfileKind::parse(value) {
        Ok(kind) => kind,
        Err(_) => {
            tracing::warn!(kind = %value, "unrecognised stored profile kind; defaulting to standard");
            ProfileKind::Standard
        }
    }
}
