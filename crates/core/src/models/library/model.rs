//! Data types for libraries; the repository lives in the sibling [`repo`]
//! module.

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

/// Persisted scan lifecycle state for a library. Written by the scan
/// orchestrator; read by the libraries list so live status survives SSE
/// reconnects (the SSE stream is live-only).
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

/// Bridge `PipelineStatus` to/from SQLite TEXT via its string representation.
impl sqlx::Type<sqlx::Sqlite> for PipelineStatus {
    fn type_info() -> <sqlx::Sqlite as sqlx::Database>::TypeInfo {
        <String as sqlx::Type<sqlx::Sqlite>>::type_info()
    }
}

impl<'r> sqlx::Decode<'r, sqlx::Sqlite> for PipelineStatus {
    fn decode(
        value: <sqlx::Sqlite as sqlx::Database>::ValueRef<'r>,
    ) -> Result<Self, Box<dyn std::error::Error + 'static + Send + Sync>> {
        let s = <String as sqlx::Decode<'r, sqlx::Sqlite>>::decode(value)?;
        match s.as_str() {
            "idle" => Ok(PipelineStatus::Idle),
            "running" => Ok(PipelineStatus::Running),
            "done" => Ok(PipelineStatus::Done),
            other => Err(format!("invalid pipeline_status value: {other}").into()),
        }
    }
}

/// Background-pipeline lifecycle for one pool (enrichment / probe).
///
/// `idle` — no run started (never run, or reset after a crash).
/// `running` — a run is in flight; the pool owns completion.
/// `done` — the last run completed; `enrichment_*`/`probe_*` counters hold
/// its final values (mirrors `last_scan_at` semantics).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PipelineStatus {
    Idle,
    Running,
    Done,
}

impl PipelineStatus {
    /// Return the SQL-compatible string representation.
    pub fn as_str(self) -> &'static str {
        match self {
            PipelineStatus::Idle => "idle",
            PipelineStatus::Running => "running",
            PipelineStatus::Done => "done",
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
    /// Background enrichment lifecycle: `idle` | `running` | `done`.
    /// Persisted so the admin cards converge without SSE (Step 5 of
    /// docs/plans/scan-pipeline-status.md).
    pub enrichment_status: PipelineStatus,
    /// Final counters of the last completed enrichment run (item-only —
    /// show tasks gate completion via the in-pool `pending_shows` counter,
    /// never these fields).
    pub enrichment_done: i64,
    pub enrichment_total: i64,
    pub enrichment_failed: i64,
    /// Final episodes-written count of the last completed enrichment run — the
    /// real signal for show-first (TV) runs, whose item counters stay 0 (D7).
    pub enrichment_episodes_written: i64,
    /// Background probe lifecycle: `idle` | `running` | `done`.
    pub probe_status: PipelineStatus,
    /// Final counters of the last completed probe run.
    pub probe_done: i64,
    pub probe_total: i64,
    pub probe_failed: i64,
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
