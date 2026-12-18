//! Library data types; the repository lives in the sibling [`repo`] module.

use crate::LibraryId;

pub use mariner_types::LibraryType;

/// Bridge `ScanStatus` to/from SQLite TEXT.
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

/// Persisted scan state, written by the scan orchestrator and read by the
/// libraries list so status survives SSE reconnects (the stream is live-only).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ScanStatus {
    Idle,
    /// A scan pipeline (walk → probe → enrich → trickplay) is in progress.
    Scanning,
}

impl ScanStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            ScanStatus::Idle => "idle",
            ScanStatus::Scanning => "scanning",
        }
    }
}

/// Bridge `PipelineStatus` to/from SQLite TEXT.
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
            "cancelled" => Ok(PipelineStatus::Cancelled),
            other => Err(format!("invalid pipeline_status value: {other}").into()),
        }
    }
}

/// Background-pipeline lifecycle for one pool.
///
/// `idle` covers never-run and reset-after-crash; `done` means the last run
/// finished and its counters hold final values; `cancelled` is the terminal
/// state of a run stopped by cancellation (later scans still catch up).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PipelineStatus {
    Idle,
    Running,
    Done,
    Cancelled,
}

impl PipelineStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            PipelineStatus::Idle => "idle",
            PipelineStatus::Running => "running",
            PipelineStatus::Done => "done",
            PipelineStatus::Cancelled => "cancelled",
        }
    }
}

/// A named media root; the name is unique and serves as the human-facing
/// identifier in the UI.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct Library {
    pub id: LibraryId,
    pub name: String,
    pub r#type: LibraryType,
    /// Root folder on the server; the empty string means "unset", and the
    /// service rejects empty paths on create/update.
    pub path: String,
    /// Whether trickplay sprite generation is enabled; defaults to `true`.
    pub trickplay_enabled: bool,
    /// Content/matching language as a normalized ISO 639-1 code (e.g. `ar`);
    /// `None` inherits the server-wide metadata-language fallback.
    #[sqlx(default)]
    pub language: Option<String>,
    /// Unix seconds of the last completed scan, `None` if never scanned.
    pub last_scan_at: Option<i64>,
    pub scan_status: ScanStatus,
    /// Persisted enrichment lifecycle, so admin cards converge without SSE.
    pub enrichment_status: PipelineStatus,
    /// Final counters of the last completed enrichment run (item-only — show
    /// tasks gate completion via the in-pool `pending_shows` counter).
    pub enrichment_done: i64,
    pub enrichment_total: i64,
    pub enrichment_failed: i64,
    /// Episodes written by the last enrichment run — the real signal for
    /// show-first (TV) runs, whose item counters stay 0.
    pub enrichment_episodes_written: i64,
    pub probe_status: PipelineStatus,
    pub probe_done: i64,
    pub probe_total: i64,
    pub probe_failed: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone)]
pub struct NewLibrary {
    pub name: String,
    pub r#type: LibraryType,
    pub path: String,
    pub trickplay_enabled: bool,
    pub language: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}
