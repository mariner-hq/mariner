//! Marker-analysis status model — one row per (show, season).
//!
//! D-7 semantics: `pending` (enqueued; crash leaves it pending → re-enqueued),
//! `completed` (analyzed — including "nothing found"), `failed` (analysis
//! failure, never conflated with an empty result). Retries are gated by
//! `attempt_count` (hard ceiling) + `analyzed_at` (exponential backoff).

use crate::domain::{SeasonId, ShowId};

/// The persisted analysis lifecycle state (D-7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::Type)]
#[sqlx(rename_all = "lowercase")]
pub enum AnalysisStatus {
    Pending,
    Completed,
    Failed,
}

/// How the actor applies `attempt_count` on an analysis upsert (D-7 retry
/// bookkeeping). The actor resolves the stored value — it is the single
/// writer, so a bump can never race a concurrent failure of the same season.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttemptCountOp {
    /// Write 0 — a fresh run: new evidence, or an admin force (ceiling bypass).
    Reset,
    /// Keep the stored value — a re-enqueue with unchanged evidence (a due
    /// retry or crash recovery) must never reset the ceiling.
    Preserve,
    /// Stored + 1 — a failed attempt.
    Bump,
}

/// One per-(show, season) analysis record.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct MarkerAnalysis {
    pub show_id: ShowId,
    pub season_id: SeasonId,
    pub status: AnalysisStatus,
    /// Stable hash of the season's episode set (D-7 freshness identity).
    pub episode_set_hash: String,
    pub episode_count: i64,
    pub algorithm_version: i64,
    pub intro_found: Option<bool>,
    pub credits_found: Option<bool>,
    pub last_error: Option<String>,
    pub attempt_count: i64,
    /// Timestamp of the last completed/failed attempt (backoff anchor).
    pub analyzed_at: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}
