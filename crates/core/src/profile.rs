//! Profile domain vocabulary — the persona kinds and avatar-key validation.

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// The persona a profile renders as. Admin-set, never user-writable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProfileKind {
    #[default]
    Standard,
    Kid,
    Grandparent,
}

impl ProfileKind {
    /// The stored and transported token.
    pub fn as_str(self) -> &'static str {
        match self {
            ProfileKind::Standard => "standard",
            ProfileKind::Kid => "kid",
            ProfileKind::Grandparent => "grandparent",
        }
    }

    /// Parse a stored token.
    pub fn parse(value: &str) -> Result<Self, ProfileError> {
        match value {
            "standard" => Ok(ProfileKind::Standard),
            "kid" => Ok(ProfileKind::Kid),
            "grandparent" => Ok(ProfileKind::Grandparent),
            other => Err(ProfileError::InvalidKind(other.to_owned())),
        }
    }
}

impl std::fmt::Display for ProfileKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Maximum display-name length (characters). Bounds the value embedded in
/// every account listing (`/auth/me`, admin user list) and the shell capsule.
pub const MAX_DISPLAY_NAME_LENGTH: usize = 64;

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

/// Validate a viewer display name — length-bounded so an unbounded value can
/// never amplify every listing it appears in.
pub fn validate_display_name(name: &str) -> Result<(), ProfileError> {
    if name.chars().count() > MAX_DISPLAY_NAME_LENGTH {
        return Err(ProfileError::InvalidDisplayName(format!(
            "display name must be at most {MAX_DISPLAY_NAME_LENGTH} characters"
        )));
    }
    Ok(())
}

/// Validate a built-in avatar key: the file stem of an asset served under
/// `web/public/avatars/` (`12`, `12-1`). The shape guard rejects anything that
/// could escape the avatar directory, so an unknown-but-well-formed key is the
/// only value that reaches the frontend, which falls back to initials.
pub fn validate_avatar_key(key: &str) -> Result<(), ProfileError> {
    if valid_avatar_key(key) {
        Ok(())
    } else {
        Err(ProfileError::InvalidAvatarKey(key.to_owned()))
    }
}

fn valid_avatar_key(key: &str) -> bool {
    match key.split_once('-') {
        None => is_one_or_two_digits(key),
        Some((base, variant)) => is_one_or_two_digits(base) && is_one_or_two_digits(variant),
    }
}

fn is_one_or_two_digits(s: &str) -> bool {
    matches!(s.len(), 1 | 2) && s.bytes().all(|b| b.is_ascii_digit())
}

/// Errors from profile persona/avatar validation.
#[derive(Error, Debug, Clone, PartialEq, Eq)]
pub enum ProfileError {
    /// The kind token is not one of the recognised personas.
    #[error("invalid profile kind: {0}")]
    InvalidKind(String),

    /// The avatar key is not a well-formed built-in key.
    #[error("invalid avatar key: {0}")]
    InvalidAvatarKey(String),

    /// The display name exceeds [`MAX_DISPLAY_NAME_LENGTH`].
    #[error("invalid display name: {0}")]
    InvalidDisplayName(String),
}
