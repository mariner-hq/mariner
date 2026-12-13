//! Probe verdict row: the last attempt's state, error, attempt budget, and the
//! source version it applied to.

use crate::ItemId;

#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::Type)]
#[sqlx(rename_all = "lowercase")]
pub enum ProbeState {
    Ok,
    Failed,
}

#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
pub struct MediaProbeState {
    pub media_item_id: ItemId,
    pub state: ProbeState,
    pub last_error: Option<String>,
    /// Consecutive failures for this source version.
    pub attempt_count: i64,
    pub source_mtime: i64,
    pub source_size: i64,
    /// A mismatch re-arms a failure.
    pub probe_version: i64,
    /// Last attempt (backoff anchor).
    pub checked_at: i64,
    pub created_at: i64,
    pub updated_at: i64,
}
