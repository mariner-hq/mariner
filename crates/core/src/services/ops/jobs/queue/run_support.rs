//! Run-support types: the verdict classifier, retry backoff and the progress
//! sink. They are self-contained.

use super::super::{JobError, JobOutcome, JobProgressUpdate, ProgressSink};
use super::engine::QueueService;
use crate::events::{JobProgressSnapshot, JobUpdated};
use crate::{JobId, JobStatus};
use mariner_db::models::job::{self, Job as JobRow, JobProgress};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Retry backoff: `base`, 2×, 4× … capped at one hour.
pub(super) fn retry_backoff_seconds(base: i64, attempts: i64) -> i64 {
    let exponent = attempts.saturating_sub(1).clamp(0, 7) as u32;
    base.max(0).saturating_mul(1_i64 << exponent).min(3_600)
}

/// Outcome of one run, after unwinding and timeout handling.
pub(super) enum Verdict {
    Succeeded(JobOutcome),
    Failed(String),
    Cancelled,
    Panicked(String),
}

impl Verdict {
    pub(super) fn from_run(
        result: Result<Result<JobOutcome, JobError>, Box<dyn std::any::Any + Send>>,
    ) -> Self {
        match result {
            Ok(Ok(outcome)) => Verdict::Succeeded(outcome),
            Ok(Err(error)) => Verdict::Failed(error.to_string()),
            Err(panic) => {
                let message = panic
                    .downcast_ref::<&str>()
                    .map(|value| (*value).to_owned())
                    .or_else(|| panic.downcast_ref::<String>().cloned())
                    .unwrap_or_else(|| "unknown panic".to_owned());
                Verdict::Panicked(message)
            }
        }
    }
}

/// Persists a handler's progress (throttled) and publishes the numeric event.
pub(super) struct QueueProgressSink {
    service: QueueService,
    kind: String,
    attempts: i64,
    interruptions: i64,
    last_write: Mutex<Option<Instant>>,
    last_update: Mutex<Option<JobProgressUpdate>>,
}

impl QueueProgressSink {
    pub(super) fn new(service: QueueService, row: &JobRow) -> Self {
        Self {
            service,
            kind: row.kind.clone(),
            attempts: row.attempts,
            interruptions: row.interruptions,
            last_write: Mutex::new(None),
            last_update: Mutex::new(None),
        }
    }
}

#[async_trait::async_trait]
impl ProgressSink for QueueProgressSink {
    async fn report(&self, job_id: JobId, update: JobProgressUpdate) {
        {
            let mut last = self
                .last_update
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if last.as_ref() == Some(&update) {
                return;
            }
            *last = Some(update);
        }
        {
            let mut last = self
                .last_write
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if last.is_some_and(|instant| instant.elapsed() < Duration::from_secs(1)) {
                return;
            }
            *last = Some(Instant::now());
        }
        let Ok(wa) = self.service.wa() else {
            return;
        };
        let now = QueueService::now();
        let stored = JobProgress {
            done: update.done,
            total: update.total,
            unit: update.unit,
            rate: update.rate,
        };
        // This sink is already throttled to one write per second, so the event
        // inherits that cadence instead of adding a second progress source.
        if !job::set_progress(wa, &job_id, &stored, now)
            .await
            .unwrap_or(false)
        {
            return;
        }
        self.service
            .emit_job_updated(JobUpdated {
                job_id,
                kind: self.kind.clone(),
                status: JobStatus::Running,
                attempts: self.attempts,
                interruptions: self.interruptions,
                progress: Some(JobProgressSnapshot {
                    done: update.done,
                    total: update.total,
                    unit: update.unit,
                    rate: update.rate,
                }),
                waiting_reason: None,
            })
            .await;
    }
}
