//! Progress reporting handed to a job handler. The engine persists the numbers
//! on the job row; no user-facing string is produced here.

use std::sync::Arc;

use crate::{JobId, ProgressUnit};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct JobProgressUpdate {
    pub done: i64,
    /// Total work when known (e.g. the probed duration in microseconds).
    pub total: Option<i64>,
    pub unit: ProgressUnit,
    /// Throughput in `unit` units per second, when the encoder reports it.
    pub rate: Option<f64>,
}

impl JobProgressUpdate {}

#[async_trait::async_trait]
pub trait ProgressSink: Send + Sync + 'static {
    async fn report(&self, job_id: JobId, update: JobProgressUpdate);
}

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

    pub fn new(job_id: JobId, sink: Arc<dyn ProgressSink>) -> Self {
        Self {
            sink: Some(sink),
            job_id: Some(job_id),
        }
    }

    /// Whether reports go anywhere; handlers may skip expensive sampling.
    pub fn is_noop(&self) -> bool {
        self.sink.is_none()
    }

    /// Cheap enough to call often: the sink throttles.
    pub async fn report(&self, update: JobProgressUpdate) {
        if let (Some(sink), Some(job_id)) = (&self.sink, &self.job_id) {
            sink.report(job_id.clone(), update).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
