//! Progress reporting handed to a job handler.
//!
//! The handler reports numbers; the engine persists them on the job row and the
//! admin panel polls them. No user-facing string is ever produced here — the
//! web client formats percentages, ETAs and "waiting" labels from the numbers.

use std::sync::Arc;

use crate::{JobId, ProgressUnit};

/// One progress tick from a handler.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct JobProgressUpdate {
    /// Work completed, in `unit` units.
    pub done: i64,
    /// Total work when known (e.g. the probed duration in microseconds).
    pub total: Option<i64>,
    pub unit: ProgressUnit,
    /// Throughput in `unit` units per second, when the encoder reports it.
    pub rate: Option<f64>,
}

impl JobProgressUpdate {
    /// Whole-percent completion, when a total is known.
    pub fn percent(&self) -> Option<f64> {
        match self.total {
            Some(total) if total > 0 => {
                Some((self.done as f64 / total as f64 * 100.0).clamp(0.0, 100.0))
            }
            _ => None,
        }
    }
}

/// Where a handler's progress goes. Implemented by the queue engine.
#[async_trait::async_trait]
pub trait ProgressSink: Send + Sync + 'static {
    async fn report(&self, job_id: JobId, update: JobProgressUpdate);
}

/// Cheap handle passed through [`JobContext`](super::JobContext).
#[derive(Clone, Default)]
pub struct ProgressReporter {
    sink: Option<Arc<dyn ProgressSink>>,
    job_id: Option<JobId>,
}

impl std::fmt::Debug for ProgressReporter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProgressReporter")
            .field("enabled", &self.sink.is_some())
            .finish()
    }
}

impl ProgressReporter {
    /// The inert reporter used by scheduled runs.
    pub fn noop() -> Self {
        Self::default()
    }

    /// A reporter bound to one queue job.
    pub fn new(job_id: JobId, sink: Arc<dyn ProgressSink>) -> Self {
        Self {
            sink: Some(sink),
            job_id: Some(job_id),
        }
    }

    /// Whether reports go anywhere (handlers may skip expensive sampling).
    pub fn is_noop(&self) -> bool {
        self.sink.is_none()
    }

    /// Report a tick. Cheap and safe to call often: the sink throttles.
    pub async fn report(&self, update: JobProgressUpdate) {
        if let (Some(sink), Some(job_id)) = (&self.sink, &self.job_id) {
            sink.report(job_id.clone(), update).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_is_clamped_and_requires_a_total() {
        let update = JobProgressUpdate {
            done: 25,
            total: Some(100),
            unit: ProgressUnit::Microseconds,
            rate: None,
        };
        assert_eq!(update.percent(), Some(25.0));
        let over = JobProgressUpdate {
            done: 200,
            ..update
        };
        assert_eq!(over.percent(), Some(100.0));
        let unknown = JobProgressUpdate {
            total: None,
            ..update
        };
        assert_eq!(unknown.percent(), None);
    }

    #[tokio::test]
    async fn noop_reports_are_inert() {
        let reporter = ProgressReporter::noop();
        assert!(reporter.is_noop());
        reporter
            .report(JobProgressUpdate {
                done: 1,
                total: Some(2),
                unit: ProgressUnit::Items,
                rate: None,
            })
            .await;
    }
}
