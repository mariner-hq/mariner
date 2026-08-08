//! Data types for libraries (ADR-023: this module holds types only; the
//! repository lives in the sibling [`repo`] module).

use crate::domain::LibraryId;
use crate::models::error::ModelError;
use std::str::FromStr;

/// Bridge `LibraryType` to/from SQLite TEXT via the existing string representation.
impl sqlx::Type<sqlx::Sqlite> for LibraryType {
    fn type_info() -> <sqlx::Sqlite as sqlx::Database>::TypeInfo {
        <String as sqlx::Type<sqlx::Sqlite>>::type_info()
    }
}

impl<'r> sqlx::Decode<'r, sqlx::Sqlite> for LibraryType {
    fn decode(
        value: <sqlx::Sqlite as sqlx::Database>::ValueRef<'r>,
    ) -> Result<Self, Box<dyn std::error::Error + 'static + Send + Sync>> {
        let s = <String as sqlx::Decode<'r, sqlx::Sqlite>>::decode(value)?;
        LibraryType::from_str(&s).map_err(|e| e.to_string().into())
    }
}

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
    type Err = ModelError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "movie" => Ok(LibraryType::Movie),
            "tv" => Ok(LibraryType::Tv),
            "music" => Ok(LibraryType::Music),
            "other" => Ok(LibraryType::Other),
            other => Err(ModelError::InvalidLibraryType(other.to_owned())),
        }
    }
}

/// Bridge `ScanStatus` to/from SQLite TEXT via its string representation.
impl sqlx::Type<sqlx::Sqlite> for ScanStatus {
    fn type_info() -> <sqlx::Sqlite as sqlx::Database>::TypeInfo {
        <String as sqlx::Type<sqlx::Sqlite>>::type_info()
    }
}

impl<'r> sqlx::Decode<'r, sqlx::Sqlite> for ScanStatus {
    fn decode(
        value: <sqlx::Sqlite as sqlx::Database>::ValueRef<'r>,
    ) -> Result<Self, Box<dyn std::error::Error + 'static + Send + Sync>> {
        let s = <String as sqlx::Decode<'r, sqlx::Sqlite>>::decode(value)?;
        match s.as_str() {
            "idle" => Ok(ScanStatus::Idle),
            "scanning" => Ok(ScanStatus::Scanning),
            other => Err(format!("invalid scan_status value: {other}").into()),
        }
    }
}

/// Persisted scan lifecycle state for a library (MAR-101). Written by the
/// scan orchestrator; read by the libraries list so live status survives SSE
/// reconnects (the SSE stream is live-only, MAR-048).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ScanStatus {
    /// No scan is running for this library.
    Idle,
    /// A scan pipeline (walk → probe → enrich → trickplay) is in progress.
    Scanning,
}

impl ScanStatus {
    /// Return the SQL-compatible string representation.
    pub fn as_str(&self) -> &'static str {
        match self {
            ScanStatus::Idle => "idle",
            ScanStatus::Scanning => "scanning",
        }
    }
}

/// A named media root (e.g. "Movies", "TV Shows", "Music").
/// One row per configured folder.
/// Names are unique — they serve as the human-facing identifier in the UI.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct Library {
    pub id: LibraryId,
    pub name: String,
    pub r#type: LibraryType,
    /// Root folder of this library on the server filesystem. Empty string
    /// means "unset" (pre-1.0 rows); the service rejects empty paths on
    /// create/update.
    pub path: String,
    /// Whether trickplay sprite generation is enabled for this library.
    /// Defaults to `true` — admins can disable per-library via DB.
    pub trickplay_enabled: bool,
    /// Unix seconds of the last completed scan, or `None` if never scanned.
    pub last_scan_at: Option<i64>,
    pub scan_status: ScanStatus,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Fields needed to create a new library row.
#[derive(Debug, Clone)]
pub struct NewLibrary {
    pub name: String,
    pub r#type: LibraryType,
    /// Root folder of this library on the server filesystem.
    pub path: String,
    /// Whether trickplay sprite generation is enabled for this library.
    pub trickplay_enabled: bool,
    pub created_at: i64,
    pub updated_at: i64,
}
