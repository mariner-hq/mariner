//! SSE fan-out subscriber.
//!
//! Receives every published event, serializes it, and pushes an
//! `(event_name, payload_json)` pair onto a `tokio::sync::broadcast` channel.
//! The `GET /api/v1/events` endpoint (in the API crate) subscribes a
//! per-client receiver to the same channel and streams it as server-sent
//! events. Carrying the name alongside the payload means the route never has
//! to re-parse the JSON to build the SSE `event:` field — that was one full
//! serde parse per connected client per event. The channel is the shared
//! real-time bridge that later features (party mode, presence, Chromecast)
//! build on.

use crate::event_subscribers::serialize_event;
use crate::events::{DomainEvent, EventEnvelope, EventSubscriber};
use async_trait::async_trait;

/// Broadcast capacity — slow clients that lag beyond this many events get
/// `RecvError::Lagged` and the SSE stream ends, prompting a reconnect.
pub const SSE_CHANNEL_CAPACITY: usize = 1024;

/// Pushes serialized [`EventEnvelope`]s onto a broadcast channel.
#[derive(Clone)]
pub struct SseSubscriber {
    tx: tokio::sync::broadcast::Sender<EventEnvelope>,
}

impl SseSubscriber {
    /// Create a subscriber bound to the shared broadcast channel.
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
        // No receivers → send fails with a SendError; that is the normal
        // "nobody is listening" case, not an error worth logging.
        let _ = self.tx.send(EventEnvelope::new(
            event.event_name(),
            event.audience(),
            payload.to_string(),
        ));
    }
}
