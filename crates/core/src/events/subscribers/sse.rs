//! SSE fan-out subscriber.
//!
//! Serializes every published event and pushes `(event_name, payload_json)` onto
//! a broadcast channel that `GET /api/v1/events` streams per client. Carrying
//! the name means the route never re-parses JSON to build the SSE `event:`
//! field.

use crate::event_subscribers::serialize_event;
use crate::events::{DomainEvent, EventEnvelope, EventSubscriber};
use async_trait::async_trait;

/// Slow clients lagging past this many events get `RecvError::Lagged` and must
/// reconnect.
pub const SSE_CHANNEL_CAPACITY: usize = 1024;

#[derive(Clone)]
pub struct SseSubscriber {
    tx: tokio::sync::broadcast::Sender<EventEnvelope>,
}

impl SseSubscriber {
    pub fn new(tx: tokio::sync::broadcast::Sender<EventEnvelope>) -> Self {
        Self { tx }
    }
}

#[async_trait]
impl EventSubscriber for SseSubscriber {
    fn interested_in(&self, _event: &dyn DomainEvent) -> bool {
        true
    }

    async fn handle(&self, event: &dyn DomainEvent) {
        let Some(payload) = serialize_event(event) else {
            return;
        };
        // No receivers is the normal "nobody listening" case, not worth logging.
        let _ = self.tx.send(EventEnvelope::new(
            event.event_name(),
            event.audience(),
            payload.to_string(),
        ));
    }
}
