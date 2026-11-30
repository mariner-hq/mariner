//! The dispatcher's in-memory wake signal.
//!
//! It is a cache rebuilt from the `jobs` table (`refresh_signal`), never a
//! source of truth: an idle or capacity-blocked queue waits on a notification
//! instead of polling the database.

use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};

/// Bumped by the dispatcher to decide when to wake.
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
