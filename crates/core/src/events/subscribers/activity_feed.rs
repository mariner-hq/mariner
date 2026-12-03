//! Activity-feed persistence subscriber.
//!
//! Persists events into `activity_feed`; insert failures are logged and swallowed
//! so a DB hiccup cannot break the scan that published the event.
use crate::event_subscribers::serialize_event;
use crate::events::{DomainEvent, EventSubscriber};
use crate::services::ActivityFeedService;
use async_trait::async_trait;
use serde_json::Value;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Bounded decoupling channel: a stalled worker drops the newest entries rather
/// than growing memory without bound during a huge scan.
const ACTIVITY_FEED_CHANNEL_CAP: usize = 1024;

struct ActivityFeedEntry {
    event_name: String,
    payload: Value,
}

/// Persists events into the activity feed via a background worker.
///
/// Clones share one sender; the worker drains and exits when the last clone drops.
pub struct ActivityFeedSubscriber {
    tx: Arc<tokio::sync::mpsc::Sender<ActivityFeedEntry>>,
    inflight: Arc<AtomicUsize>,
}

impl ActivityFeedSubscriber {
    /// Create a subscriber and spawn its background persistence worker.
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

    /// Block until all previously-enqueued entries are persisted (tests only).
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
        // Per-second live hints are not audit facts: they would flood the feed
        // (~1 800 rows for one 30-minute preparation) and evict real history.
        !crate::events::is_transient(event)
    }

    async fn handle(&self, event: &dyn DomainEvent) {
        let Some(payload) = serialize_event(event) else {
            return;
        };
        self.inflight.fetch_add(1, Ordering::Relaxed);
        // Non-blocking: when the channel is full (worker stalled) the newest
        // entry is dropped and its inflight count rolled back.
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
