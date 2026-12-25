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
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

/// Bounded decoupling channel: a stalled worker drops the newest entries rather
/// than growing memory without bound during a huge scan.
const ACTIVITY_FEED_CHANNEL_CAP: usize = 1024;

struct ActivityFeedEntry {
    event_name: String,
    payload: Value,
}

async fn record_entry(
    service: &ActivityFeedService,
    inflight: &Arc<AtomicUsize>,
    entry: ActivityFeedEntry,
) {
    if let Err(e) = service.record(&entry.event_name, &entry.payload).await {
        tracing::warn!(
            event = "activity_feed.record_failed",
            event_name = %entry.event_name,
            error = %e,
            "activity feed record failed"
        );
    }
    inflight.fetch_sub(1, Ordering::Relaxed);
}

/// Persists events into the activity feed via a background worker.
///
/// Clones share one sender; the worker drains and exits when the last clone drops.
pub struct ActivityFeedSubscriber {
    tx: Arc<tokio::sync::mpsc::Sender<ActivityFeedEntry>>,
    inflight: Arc<AtomicUsize>,
    shutdown: CancellationToken,
    worker: Arc<tokio::sync::Mutex<Option<JoinHandle<()>>>>,
}

impl ActivityFeedSubscriber {
    /// Create a subscriber and spawn its background persistence worker.
    pub fn new(service: ActivityFeedService) -> Self {
        let (tx, mut rx) =
            tokio::sync::mpsc::channel::<ActivityFeedEntry>(ACTIVITY_FEED_CHANNEL_CAP);
        let inflight = Arc::new(AtomicUsize::new(0));
        let inflight_worker = Arc::clone(&inflight);
        let shutdown = CancellationToken::new();
        let worker_shutdown = shutdown.clone();

        let handle = tokio::spawn(async move {
            let mut cancelled = std::pin::pin!(worker_shutdown.cancelled_owned());
            loop {
                tokio::select! {
                    biased;
                    entry = rx.recv() => {
                        let Some(entry) = entry else { break };
                        record_entry(&service, &inflight_worker, entry).await;
                    }
                    _ = cancelled.as_mut() => {
                        // Producers are already stopped when shutdown is called;
                        // drain anything queued before closing the worker.
                        while let Ok(entry) = rx.try_recv() {
                            record_entry(&service, &inflight_worker, entry).await;
                        }
                        break;
                    }
                }
            }
        });

        Self {
            tx: Arc::new(tx),
            inflight,
            shutdown,
            worker: Arc::new(tokio::sync::Mutex::new(Some(handle))),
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

    /// Stop accepting new work, drain the bounded queue, and join the worker.
    pub async fn shutdown(&self) {
        self.shutdown.cancel();
        if let Some(handle) = self.worker.lock().await.take() {
            let _ = handle.await;
        }
    }
}

impl Clone for ActivityFeedSubscriber {
    fn clone(&self) -> Self {
        Self {
            tx: Arc::clone(&self.tx),
            inflight: Arc::clone(&self.inflight),
            shutdown: self.shutdown.clone(),
            worker: Arc::clone(&self.worker),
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
