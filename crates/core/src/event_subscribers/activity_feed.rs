//! Activity-feed persistence subscriber (MAR-048).
//!
//! Persists every published event into the `activity_feed` table for later
//! in-app display. Insert failures are logged and swallowed — a database
//! hiccup must never break the scan that published the event (ADR-025).

use crate::event_subscribers::serialize_event;
use crate::events::{DomainEvent, EventSubscriber};
use crate::services::ActivityFeedService;
use async_trait::async_trait;

/// Persists events into the activity feed.
#[derive(Clone)]
pub struct ActivityFeedSubscriber {
    service: ActivityFeedService,
}

impl ActivityFeedSubscriber {
    /// Create a subscriber backed by the activity-feed service.
    pub fn new(service: ActivityFeedService) -> Self {
        Self { service }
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
        if let Err(e) = self.service.record(event.event_name(), &payload).await {
            tracing::warn!(
                event = "activity_feed.record_failed",
                error = %e,
                "activity feed record failed"
            );
        }
    }
}
