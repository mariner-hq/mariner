//! On-demand job queue: enqueue, dispatch, progress, cancellation, retries.

mod engine;

#[cfg(test)]
mod tests;

pub use engine::{EnqueueOutcome, EnqueueRequest, QueueConfig, QueueError, QueueService};
