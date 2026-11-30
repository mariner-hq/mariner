//! On-demand job queue: enqueue, dispatch, progress, cancellation, retries.

mod admin;
mod engine;
mod notify;
mod run_support;
mod signal;

#[cfg(test)]
mod tests;

pub use admin::QueueSummary;
pub use engine::{
    EnqueueOutcome, EnqueueRequest, QueueConfig, QueueError, QueueRecoveryReport, QueueService,
};
