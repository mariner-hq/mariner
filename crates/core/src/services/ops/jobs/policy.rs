//! How the on-demand queue runs a job kind.
//!
//! The policy is declared once, next to the handler (`.queue(policy)`), so a
//! kind cannot be enqueued with semantics nobody chose.

/// What boot reconciliation does with a job whose run was interrupted by
/// process death.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecoverPolicy {
    /// Put it back in the queue (bounded by `max_interruptions`).
    Requeue,
    /// Mark it failed — the work must be re-requested by its owner.
    Fail,
}

/// Per-kind queue behaviour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QueuePolicy {
    /// Maximum in-flight runs of this kind (at least 1).
    pub concurrency: usize,
    /// Dispatch priority: higher runs first.
    pub priority: i64,
    /// Runs that may produce a verdict before the job is terminally failed.
    /// `0` = no automatic retry (the UI offers a manual retry instead).
    pub max_attempts: i64,
    /// Claims a process restart may swallow before the job is failed.
    pub max_interruptions: i64,
    /// Optional wall-clock limit for one run.
    pub timeout_seconds: Option<u64>,
    /// Whether the run defers while playback is live (see the queue dispatcher).
    pub politeness: bool,
    /// How long a parked run waits before proceeding anyway. `0` = park
    /// indefinitely.
    pub politeness_grace_seconds: u64,
    /// Boot behaviour after an interrupted run.
    pub recover: RecoverPolicy,
}

impl Default for QueuePolicy {
    fn default() -> Self {
        Self {
            concurrency: 1,
            priority: 0,
            max_attempts: 0,
            max_interruptions: 2,
            timeout_seconds: None,
            politeness: false,
            politeness_grace_seconds: 600,
            recover: RecoverPolicy::Requeue,
        }
    }
}

impl QueuePolicy {
    pub fn new() -> Self {
        Self::default()
    }

    /// Cap how many runs of this kind may be in flight at once.
    pub fn with_concurrency(mut self, concurrency: usize) -> Self {
        self.concurrency = concurrency.max(1);
        self
    }

    /// Higher priorities are dispatched first.
    pub fn with_priority(mut self, priority: i64) -> Self {
        self.priority = priority;
        self
    }

    /// Allow `attempts` verdict-producing runs (`0` = manual retry only).
    pub fn with_max_attempts(mut self, attempts: i64) -> Self {
        self.max_attempts = attempts.max(0);
        self
    }

    /// Fail a run that exceeds `seconds`.
    pub fn with_timeout_seconds(mut self, seconds: u64) -> Self {
        self.timeout_seconds = Some(seconds);
        self
    }

    /// Defer this kind while playback is live.
    pub fn with_politeness(mut self, grace_seconds: u64) -> Self {
        self.politeness = true;
        self.politeness_grace_seconds = grace_seconds;
        self
    }

    /// Boot behaviour after an interruption.
    pub fn with_recover(mut self, recover: RecoverPolicy) -> Self {
        self.recover = recover;
        self
    }

    /// How often to re-check the politeness gate while parked. Bounded so a
    /// parked job never turns into a busy loop.
    pub const fn politeness_recheck_seconds(&self) -> u64 {
        // The gate has no completion signal today (HLS sessions end silently),
        // so a parked job re-checks periodically. Any value shorter than the
        // grace is enough; 15 s keeps a finishing playback responsive.
        if self.politeness_grace_seconds > 0 && self.politeness_grace_seconds < 15 {
            self.politeness_grace_seconds
        } else {
            15
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_conservative() {
        let policy = QueuePolicy::default();
        assert_eq!(policy.concurrency, 1);
        assert_eq!(policy.max_attempts, 0);
        assert_eq!(policy.max_interruptions, 2);
        assert!(!policy.politeness);
        assert_eq!(policy.recover, RecoverPolicy::Requeue);
    }

    #[test]
    fn concurrency_never_drops_to_zero() {
        assert_eq!(QueuePolicy::new().with_concurrency(0).concurrency, 1);
        assert_eq!(QueuePolicy::new().with_concurrency(3).concurrency, 3);
    }

    #[test]
    fn politeness_recheck_is_bounded_by_the_grace() {
        let parked = QueuePolicy::new().with_politeness(600);
        assert_eq!(parked.politeness_recheck_seconds(), 15);
        let short = QueuePolicy::new().with_politeness(5);
        assert_eq!(short.politeness_recheck_seconds(), 5);
    }
}
