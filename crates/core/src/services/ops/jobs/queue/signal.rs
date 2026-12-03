//! The dispatcher's in-memory wake signal, rebuilt from the `jobs` table — never a
//! source of truth. A blocked queue waits on it instead of polling the database.

use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};

/// Bumped by the dispatcher to decide when to wake. `next_available_at` stores
/// `None` as `i64::MAX`, so "no rate limit" is never mistaken for a due time.
#[derive(Debug, Default)]
pub(super) struct QueueSignal {
    queued: AtomicU64,
    next_available_at: AtomicI64,
}

impl QueueSignal {
    pub(super) fn set(&self, queued: u64, next_available_at: Option<i64>) {
        self.queued.store(queued, Ordering::Relaxed);
        self.next_available_at
            .store(next_available_at.unwrap_or(i64::MAX), Ordering::Relaxed);
    }

    pub(super) fn queued(&self) -> u64 {
        self.queued.load(Ordering::Relaxed)
    }

    pub(super) fn next_available_at(&self) -> i64 {
        self.next_available_at.load(Ordering::Relaxed)
    }
}
