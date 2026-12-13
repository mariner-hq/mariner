//! Probe verdict semantics: the effective pending/ok/failed state, the
//! on-demand enqueue gate, and the background retry budget.

use mariner_db::models::probe_state::{MediaProbeState, ProbeState};
use mariner_media::probe::ProbeError;
use mariner_types::PROBE_VERSION;

/// Attempts before a failure stays terminal until the source or rules change.
pub const PROBE_MAX_ATTEMPTS: i64 = 3;
/// First retry delay; doubles per attempt.
pub const PROBE_BACKOFF_BASE_SECONDS: i64 = 3_600;
/// Ceiling on the retry delay.
pub const PROBE_BACKOFF_CAP_SECONDS: i64 = 86_400;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProbeStatus {
    Pending,
    Ok,
    Failed,
}

impl ProbeStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            ProbeStatus::Pending => "pending",
            ProbeStatus::Ok => "ok",
            ProbeStatus::Failed => "failed",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeStatusView {
    pub status: ProbeStatus,
    pub error: Option<String>,
    pub attempts: i64,
}

impl ProbeStatusView {
    pub fn pending() -> Self {
        Self {
            status: ProbeStatus::Pending,
            error: None,
            attempts: 0,
        }
    }

    fn ok() -> Self {
        Self {
            status: ProbeStatus::Ok,
            ..Self::pending()
        }
    }
}

fn evidence_matches(state: &MediaProbeState, source_mtime: i64, source_size: i64) -> bool {
    state.source_mtime == source_mtime && state.source_size == source_size
}

fn version_matches(state: &MediaProbeState) -> bool {
    state.probe_version == PROBE_VERSION
}

/// Errors that describe the file itself; environmental faults leave the item
/// pending so on-demand reads can retry.
pub fn is_terminal_probe_error(error: &ProbeError) -> bool {
    matches!(
        error,
        ProbeError::FfprobeFailed { .. } | ProbeError::InvalidJson(_)
    )
}

/// Resolve the verdict for the current file version; a matching failure wins
/// over a stale summary and a rules-version change re-arms it.
pub fn effective_probe_status(
    state: Option<&MediaProbeState>,
    source_mtime: i64,
    source_size: i64,
    summary_present: bool,
    summary_fresh: bool,
) -> ProbeStatusView {
    if let Some(state) = state {
        // A verdict for another file version says nothing about this one, even
        // when mtime freshness still trusts the old summary.
        if !evidence_matches(state, source_mtime, source_size) {
            return ProbeStatusView::pending();
        }
        match state.state {
            ProbeState::Ok if summary_present => return ProbeStatusView::ok(),
            ProbeState::Ok => return ProbeStatusView::pending(),
            ProbeState::Failed if version_matches(state) => {
                return ProbeStatusView {
                    status: ProbeStatus::Failed,
                    error: state.last_error.clone(),
                    attempts: state.attempt_count,
                };
            }
            ProbeState::Failed => return ProbeStatusView::pending(),
        }
    }
    if summary_fresh {
        ProbeStatusView::ok()
    } else {
        ProbeStatusView::pending()
    }
}

/// On-demand reads never retry a terminal failure for the same file version.
pub fn on_demand_probe_allowed(
    state: Option<&MediaProbeState>,
    source_mtime: i64,
    source_size: i64,
) -> bool {
    !matches!(
        state,
        Some(state)
            if state.state == ProbeState::Failed
                && evidence_matches(state, source_mtime, source_size)
                && version_matches(state)
    )
}

/// Scans retry a failure only while its budget lasts and the backoff elapses.
pub fn background_retry_due(
    state: Option<&MediaProbeState>,
    source_mtime: i64,
    source_size: i64,
    now: i64,
) -> bool {
    match state {
        Some(state)
            if evidence_matches(state, source_mtime, source_size) && version_matches(state) =>
        {
            match state.state {
                // An `ok` verdict without a fresh technical row is inconsistent;
                // let the probe heal it.
                ProbeState::Ok => true,
                ProbeState::Failed => {
                    state.attempt_count < PROBE_MAX_ATTEMPTS
                        && now >= state.checked_at + probe_backoff_seconds(state.attempt_count)
                }
            }
        }
        _ => true,
    }
}

fn probe_backoff_seconds(attempt_count: i64) -> i64 {
    let exponent = attempt_count.saturating_sub(1).clamp(0, 10) as u32;
    PROBE_BACKOFF_BASE_SECONDS
        .saturating_mul(1_i64 << exponent)
        .min(PROBE_BACKOFF_CAP_SECONDS)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ItemId;

    fn state(probe_state: ProbeState, attempt_count: i64) -> MediaProbeState {
        MediaProbeState {
            media_item_id: ItemId::new(),
            state: probe_state,
            last_error: Some("ffprobe failed".to_owned()),
            attempt_count,
            source_mtime: 100,
            source_size: 1_024,
            probe_version: PROBE_VERSION,
            checked_at: 1_000,
            created_at: 1_000,
            updated_at: 1_000,
        }
    }

    #[test]
    fn failed_state_is_reported_for_the_same_file_version() {
        let row = state(ProbeState::Failed, 1);
        let view = effective_probe_status(Some(&row), 100, 1_024, false, false);
        assert_eq!(view.status, ProbeStatus::Failed);
        assert_eq!(view.attempts, 1);
    }

    #[test]
    fn a_changed_file_rearms_a_failed_state() {
        let row = state(ProbeState::Failed, 2);
        let view = effective_probe_status(Some(&row), 101, 1_024, false, false);
        assert_eq!(view.status, ProbeStatus::Pending);
        assert_eq!(view.attempts, 0);
    }

    #[test]
    fn a_new_probe_version_rearms_a_failed_state() {
        let mut row = state(ProbeState::Failed, 2);
        row.probe_version = PROBE_VERSION - 1;
        let view = effective_probe_status(Some(&row), 100, 1_024, false, false);
        assert_eq!(view.status, ProbeStatus::Pending);
    }

    #[test]
    fn ok_state_is_trusted_for_matching_evidence() {
        let row = state(ProbeState::Ok, 0);
        assert_eq!(
            effective_probe_status(Some(&row), 100, 1_024, true, false).status,
            ProbeStatus::Ok
        );
        assert_eq!(
            effective_probe_status(Some(&row), 100, 1_024, false, false).status,
            ProbeStatus::Pending
        );
    }

    #[test]
    fn a_size_only_change_rearms_an_ok_state() {
        let row = state(ProbeState::Ok, 0);
        let view = effective_probe_status(Some(&row), 100, 2_048, true, true);
        assert_eq!(view.status, ProbeStatus::Pending);
    }

    #[test]
    fn legacy_summary_without_a_state_row_is_ok() {
        assert_eq!(
            effective_probe_status(None, 100, 1_024, true, true).status,
            ProbeStatus::Ok
        );
        assert_eq!(
            effective_probe_status(None, 100, 1_024, false, false).status,
            ProbeStatus::Pending
        );
    }

    #[test]
    fn only_file_errors_produce_a_verdict() {
        assert!(is_terminal_probe_error(&ProbeError::FfprobeFailed {
            status: "exit status: 1".to_owned(),
            stderr: "invalid data".to_owned(),
        }));
        assert!(is_terminal_probe_error(&ProbeError::InvalidJson(
            "not json".to_owned()
        )));
        assert!(!is_terminal_probe_error(&ProbeError::FfprobeNotFound(
            "ffprobe".to_owned()
        )));
        assert!(!is_terminal_probe_error(&ProbeError::TimedOut(
            std::time::Duration::from_secs(30)
        )));
        assert!(!is_terminal_probe_error(&ProbeError::Cancelled));
    }

    #[test]
    fn on_demand_blocks_only_a_current_terminal_failure() {
        let row = state(ProbeState::Failed, 1);
        assert!(!on_demand_probe_allowed(Some(&row), 100, 1_024));
        assert!(on_demand_probe_allowed(Some(&row), 101, 1_024));
        assert!(on_demand_probe_allowed(None, 100, 1_024));
    }

    #[test]
    fn background_retry_respects_budget_and_backoff() {
        let mut row = state(ProbeState::Failed, 1);
        assert!(!background_retry_due(Some(&row), 100, 1_024, 1_000 + 3_599));
        assert!(background_retry_due(Some(&row), 100, 1_024, 1_000 + 3_600));

        row.attempt_count = PROBE_MAX_ATTEMPTS;
        assert!(!background_retry_due(Some(&row), 100, 1_024, i64::MAX));

        assert!(background_retry_due(Some(&row), 101, 1_024, 1_000));
    }
}
