//! On-demand job queue: enqueue, dispatch, progress, cancellation, retries.

mod admin;
mod engine;
mod run_support;

#[cfg(test)]
mod tests;

pub use admin::QueueSummary;
pub use engine::{
    EnqueueOutcome, EnqueueRequest, QueueConfig, QueueError, QueueRecoveryReport, QueueService,
};
