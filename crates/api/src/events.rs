//! Domain-event subscriber wiring (ADR-025).
//!
//! [`LoggingSubscriber`] is the first consumer of the event bus: it logs every
//! published event and proves the plumbing end-to-end without adding real side
//! effects. Search indexing, cache refresh, WebSocket notifications, metrics,
//! and audit logging arrive as their own subscribers in later tasks.

use async_trait::async_trait;
use mariner_core::events::{DomainEvent, EventSubscriber};

/// Logs every domain event at info level.
pub struct LoggingSubscriber;

#[async_trait]
impl EventSubscriber for LoggingSubscriber {
    fn interested_in(&self, _event: &dyn DomainEvent) -> bool {
        true
    }

    async fn handle(&self, event: &dyn DomainEvent) {
        tracing::info!(event = event.event_name(), ?event, "domain event");
    }
}
