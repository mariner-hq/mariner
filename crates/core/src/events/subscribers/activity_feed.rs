//! Activity-feed persistence subscriber.
//!
//! Persists every published event into the `activity_feed` table for later
//! in-app display. Insert failures are logged and swallowed — a database
//! hiccup must never break the scan that published the event.
//!
/// Writes are offloaded to a background worker via a bounded channel so
/// that `publish` returns immediately — a slow DB write (e.g. SQLite
/// write-lock contention from enrichment workers) does not stall event
/// delivery to other subscribers or block the scan pipeline. A stalled
/// worker drops the *newest* entries (drop-new, so ordering is never
/// violated): the feed is capped at 10k rows / 30 days anyway, and stale
/// events are low-value.
use crate::event_subscribers::serialize_event;
use crate::events::{DomainEvent, EventSubscriber};
use crate::services::ActivityFeedService;
use async_trait::async_trait;
use serde_json::Value;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Bounded decoupling channel between `handle` and the DB worker — a
/// stalled worker drops the newest entries instead of letting memory grow
/// without bound during a huge scan (SONIC-2026-08-16).
const ACTIVITY_FEED_CHANNEL_CAP: usize = 1024;

/// Event names that are live state hints only, never audit entries.
///
/// `download.updated` is published at most once per second while a copy is
/// being prepared and carries no owner identity (the audience scopes it), so
/// the feed could neither attribute nor meaningfully retain it.
const TRANSIENT_EVENTS: &[&str] = &[crate::events::DownloadUpdated::EVENT_NAME];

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
    tx: Arc<tokio::sync::mpsc::Sender<ActivityFeedEntry>>,
    /// Number of entries enqueued but not yet persisted by the worker.
    /// Primarily used by [`flush`](Self::flush) in tests.
    inflight: Arc<AtomicUsize>,
}

impl ActivityFeedSubscriber {
    /// Create a subscriber backed by the activity-feed service.
    ///
    /// Spawns a single background worker that serializes all DB inserts
    /// through a bounded channel — `handle` pushes to the channel and
    /// returns immediately, decoupling event publication from DB throughput.
    pub fn new(service: ActivityFeedService) -> Self {
        let (tx, mut rx) =
            tokio::sync::mpsc::channel::<ActivityFeedEntry>(ACTIVITY_FEED_CHANNEL_CAP);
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
    fn interested_in(&self, event: &dyn DomainEvent) -> bool {
        // Per-second live hints are not audit facts. Persisting them would
        // flood the admin-visible feed (a 30-minute preparation alone is
        // ~1 800 rows) and evict real audit history from the 10k cap.
        !TRANSIENT_EVENTS.contains(&event.event_name())
    }

    async fn handle(&self, event: &dyn DomainEvent) {
        let Some(payload) = serialize_event(event) else {
            return;
        };
        self.inflight.fetch_add(1, Ordering::Relaxed);
        // Non-blocking: push to the channel and return immediately.
        // The background worker persists to the DB at its own pace. When the
        // channel is full (worker stalled), drop the new entry — the counter
        // is corrected and stale feed events are low-value.
        if self
            .tx
            .try_send(ActivityFeedEntry {
                event_name: event.event_name().to_owned(),
                payload,
            })
            .is_err()
        {
            self.inflight.fetch_sub(1, Ordering::Relaxed);
        }
    }
}
