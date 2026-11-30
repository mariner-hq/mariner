//! Webhook dispatch subscriber.
//!
//! On every event, queries the enabled webhook configs subscribed to that
//! event name and spawns one fire-and-forget delivery task per matching URL.
//! The delivery tasks (with bounded retry) run on their own tasks — the
//! publisher's task only waits for the config lookup, never for outbound
//! HTTP.

use crate::event_subscribers::serialize_event;
use crate::events::{DomainEvent, EventSubscriber};
use crate::services::WebhookService;
use async_trait::async_trait;

/// Dispatches events to admin-configured webhook URLs.
#[derive(Clone)]
pub struct WebhookSubscriber {
    service: WebhookService,
}

impl WebhookSubscriber {
    /// Create a subscriber backed by the webhook service.
    pub fn new(service: WebhookService) -> Self {
        Self { service }
    }
}

#[async_trait]
impl EventSubscriber for WebhookSubscriber {
    fn interested_in(&self, event: &dyn DomainEvent) -> bool {
        // Progress ticks are live-state hints, not webhook-worthy facts: a
        // 1/s job/download would hammer every configured endpoint. The
        // terminal transition still dispatches.
        !crate::events::is_transient(event)
    }

    async fn handle(&self, event: &dyn DomainEvent) {
        // Cheap pre-check: the common case is zero webhooks configured — skip
        // the per-event config query entirely (a full-table scan per published
        // event was the dominant event cost during scans).
        if !self.service.has_enabled() {
            return;
        }
        let Some(payload) = serialize_event(event) else {
            return;
        };
        // Serialize once per event — each spawned delivery task receives a
        // clone of the JSON string rather than a clone of the Value tree
        // (which would force a second serde round-trip inside reqwest's
        //  json call).
        let payload_json = payload.to_string();
        let configs = match self
            .service
            .find_enabled_for_event(event.event_name())
            .await
        {
            Ok(configs) => configs,
            Err(e) => {
                tracing::warn!(
                    event = "webhook.config_lookup_failed",
                    error = %e,
                    "webhook config lookup failed"
                );
                return;
            }
        };
        for config in configs {
            let service = self.service.clone();
            let json = payload_json.clone();
            // Fire-and-forget: spawn one task per webhook URL. `deliver`
            // contains its own errors (bounded retry with logging) and never
            // panics — the service tests cover the delivery path directly.
            // Dropping the JoinHandle is intentional: we do not block or
            // double-spawn to log panics because `deliver` has no panicking
            // paths.
            tokio::spawn(async move {
                service.deliver(&config, &json).await;
            });
        }
    }
}
