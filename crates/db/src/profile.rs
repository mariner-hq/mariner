//! Stored profile-kind parsing (database write/read path).

use mariner_types::ProfileKind;

/// Stored tokens are only written through [`ProfileKind::as_str`], so an unknown
/// value is corruption — log it and fall back rather than swallow it.
pub fn parse_stored_kind(value: &str) -> ProfileKind {
    match ProfileKind::parse(value) {
        Ok(kind) => kind,
        Err(_) => {
            tracing::warn!(kind = %value, "unrecognised stored profile kind; defaulting to standard");
            ProfileKind::Standard
        }
    }
}
