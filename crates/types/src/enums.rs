//! Shared enums that cross the persistence and API boundaries.

use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::TypeError;

/// Discriminator for the type of media a library holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LibraryType {
    Movie,
    Tv,
    Music,
    Other,
}

impl LibraryType {
    /// Return the SQL-compatible string representation.
    pub fn as_str(&self) -> &'static str {
        match self {
            LibraryType::Movie => "movie",
            LibraryType::Tv => "tv",
            LibraryType::Music => "music",
            LibraryType::Other => "other",
        }
    }
}

impl FromStr for LibraryType {
    type Err = TypeError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "movie" => Ok(LibraryType::Movie),
            "tv" => Ok(LibraryType::Tv),
            "music" => Ok(LibraryType::Music),
            "other" => Ok(LibraryType::Other),
            other => Err(TypeError::InvalidLibraryType(other.to_owned())),
        }
    }
}

/// Bridge `LibraryType` to/from SQLite TEXT via the existing string representation.
#[cfg(feature = "sqlx")]
impl sqlx::Type<sqlx::Sqlite> for LibraryType {
    fn type_info() -> <sqlx::Sqlite as sqlx::Database>::TypeInfo {
        <String as sqlx::Type<sqlx::Sqlite>>::type_info()
    }
}

#[cfg(feature = "sqlx")]
impl<'r> sqlx::Decode<'r, sqlx::Sqlite> for LibraryType {
    fn decode(
        value: <sqlx::Sqlite as sqlx::Database>::ValueRef<'r>,
    ) -> Result<Self, Box<dyn std::error::Error + 'static + Send + Sync>> {
        let s = <String as sqlx::Decode<'r, sqlx::Sqlite>>::decode(value)?;
        LibraryType::from_str(&s).map_err(|e| e.to_string().into())
    }
}

/// The kind of segment a marker describes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "sqlx", derive(sqlx::Type))]
#[cfg_attr(feature = "sqlx", sqlx(rename_all = "lowercase"))]
pub enum MarkerKind {
    /// A plain embedded chapter (also serves MAR-070 chapter jump).
    Chapter,
    /// The opening title sequence — skippable.
    Intro,
    /// The closing credits — skippable.
    Credits,
}

/// Where a marker came from. Layered, non-destructive (D-2): replacement is
/// source-scoped; the player prefers manual > detection > embedded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "sqlx", derive(sqlx::Type))]
#[cfg_attr(feature = "sqlx", sqlx(rename_all = "lowercase"))]
pub enum MarkerSource {
    /// Extracted from the file's embedded chapter markers via ffprobe.
    Embedded,
    /// Derived from cross-episode audio-similarity analysis.
    Detection,
    /// Set by an admin (overrides lower layers without deleting them).
    Manual,
}

/// Which detection method produced a `Detection`-source row (D-17).
/// Diagnostic provenance for the corpus pass — never read by the player, the
/// API DTO, or D-2 precedence; `NULL` on embedded/manual rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "sqlx", derive(sqlx::Type))]
#[cfg_attr(feature = "sqlx", sqlx(rename_all = "lowercase"))]
pub enum DetectionMethod {
    /// Cross-episode audio consensus (D-6) — the primary detector.
    Audio,
    /// Single-episode structural fallback: a sustained black-frame run near
    /// the file end (D-11/D-13) — credits with episode-specific music.
    Structural,
    /// Both signals fired and were fused (D-11 amendment): union of
    /// contiguous/overlapping intervals, else the longer interval wins.
    Fused,
}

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

/// Errors from profile persona/avatar validation.
#[derive(thiserror::Error, Debug, Clone, PartialEq, Eq)]
pub enum ProfileError {
    /// The kind token is not one of the recognised personas.
    #[error("invalid profile kind: {0}")]
    InvalidKind(String),

    /// The avatar key is not a well-formed built-in key.
    #[error("invalid avatar key: {0}")]
    InvalidAvatarKey(String),

    /// The display name exceeds the maximum length.
    #[error("invalid display name: {0}")]
    InvalidDisplayName(String),
}
