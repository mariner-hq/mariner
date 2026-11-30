//! Construction of the admin `job.updated` payload.
//!
//! The event is an invalidation hint, deliberately payload-minimal: catalog
//! kind and numeric state only — never a subject title/path or owner identity.
//! The job row remains the source of truth.

use crate::events::{JobProgressSnapshot, JobUpdated};
use mariner_db::models::job::Job as JobRow;

/// Build the admin-audience event payload from a persisted job row.
pub(super) fn from_row(row: &JobRow) -> JobUpdated {
    JobUpdated {
        job_id: row.id.clone(),
        kind: row.kind.clone(),
        status: row.status,
        attempts: row.attempts,
        interruptions: row.interruptions,
        progress: progress_from_row(row),
        waiting_reason: row.waiting_reason,
    }
}

fn progress_from_row(row: &JobRow) -> Option<JobProgressSnapshot> {
    match (row.progress_done, row.progress_unit) {
        (Some(done), Some(unit)) => Some(JobProgressSnapshot {
            done,
            total: row.progress_total,
            unit,
            rate: row.progress_rate,
        }),
        // A partially persisted snapshot is not a fact worth broadcasting.
        _ => None,
    }
}
