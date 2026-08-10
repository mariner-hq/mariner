//! Activity-feed persistence subscriber (MAR-048).
//!
//! Persists every published event into the `activity_feed` table for later
//! in-app display. Insert failures are logged and swallowed — a database
//! hiccup must never break the scan that published the event (ADR-025).
//!
//! Writes are offloaded to a background worker via an unbounded channel so
//! that `publish()` returns immediately — a slow DB write (e.g. SQLite
//! write-lock contention from enrichment workers) does not stall event
//! delivery to other subscribers or block the scan pipeline.

use crate::event_subscribers::serialize_event;
use crate::events::{DomainEvent, EventSubscriber};
use crate::services::ActivityFeedService;
use async_trait::async_trait;
use serde_json::Value;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

struct ActivityFeedEntry {
    event_name: String,
    payload: Value,
}

/// Persists events into the activity feed via a background worker.
///
/// Clones share the same sender — the worker lives for the lifetime of the
/// last clone. When all clones are dropped the channel closes and the worker
/// exits after draining remaining entries.
pub struct ActivityFeedSubscriber {
    tx: Arc<tokio::sync::mpsc::UnboundedSender<ActivityFeedEntry>>,
    /// Number of entries enqueued but not yet persisted by the worker.
    /// Primarily used by [`flush`](Self::flush) in tests.
    inflight: Arc<AtomicUsize>,
}

impl ActivityFeedSubscriber {
    /// Create a subscriber backed by the activity-feed service.
    ///
    /// Spawns a single background worker that serializes all DB inserts
    /// through an unbounded channel — `handle()` pushes to the channel and
    /// returns immediately, decoupling event publication from DB throughput.
    pub fn new(service: ActivityFeedService) -> Self {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<ActivityFeedEntry>();
        let inflight = Arc::new(AtomicUsize::new(0));
        let inflight_worker = Arc::clone(&inflight);

        tokio::spawn(async move {
            while let Some(entry) = rx.recv().await {
                if let Err(e) = service.record(&entry.event_name, &entry.payload).await {
                    tracing::warn!(
                        event = "activity_feed.record_failed",
                        event_name = %entry.event_name,
                        error = %e,
                        "activity feed record failed"
                    );
                }
                inflight_worker.fetch_sub(1, Ordering::Relaxed);
            }
        });

        Self {
            tx: Arc::new(tx),
            inflight,
        }
    }

    /// Block until all previously-enqueued entries have been persisted.
    ///
    /// Used by tests that publish events and immediately query the feed
    /// endpoint. In production the feed is eventually consistent — this
    /// method is not needed because the UI polls or streams SSE.
    pub async fn flush(&self) {
        loop {
            let n = self.inflight.load(Ordering::Relaxed);
            if n == 0 {
                return;
            }
            tokio::task::yield_now().await;
        }
    }
}

impl Clone for ActivityFeedSubscriber {
    fn clone(&self) -> Self {
        Self {
            tx: Arc::clone(&self.tx),
            inflight: Arc::clone(&self.inflight),
        }
    }
}

#[async_trait]
impl EventSubscriber for ActivityFeedSubscriber {
    fn interested_in(&self, _event: &dyn DomainEvent) -> bool {
        true
    }

    async fn handle(&self, event: &dyn DomainEvent) {
        let Some(payload) = serialize_event(event) else {
            return;
        };
        self.inflight.fetch_add(1, Ordering::Relaxed);
        // Non-blocking: push to the channel and return immediately.
        // The background worker persists to the DB at its own pace.
        let _ = self.tx.send(ActivityFeedEntry {
            event_name: event.event_name().to_owned(),
            payload,
        });
    }
}
