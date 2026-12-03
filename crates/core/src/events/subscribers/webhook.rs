//! Webhook dispatch subscriber: for each event, one fire-and-forget delivery task
//! per subscribed enabled URL, so the publisher never waits on outbound HTTP (each
//! delivery retries within its own bounded budget).

use crate::event_subscribers::serialize_event;
use crate::events::{DomainEvent, EventSubscriber};
use crate::services::WebhookService;
use async_trait::async_trait;

#[derive(Clone)]
pub struct WebhookSubscriber {
    service: WebhookService,
}

impl WebhookSubscriber {
    pub fn new(service: WebhookService) -> Self {
        Self { service }
    }
}

#[async_trait]
impl EventSubscriber for WebhookSubscriber {
    fn interested_in(&self, event: &dyn DomainEvent) -> bool {
        // Progress ticks are live-state hints, not webhook-worthy facts: a 1/s job would
        // hammer every endpoint. The terminal transition still dispatches.
        !crate::events::is_transient(event)
    }

    async fn handle(&self, event: &dyn DomainEvent) {
        // Cheap pre-check: the common case is zero webhooks configured, so the per-event
        // config query (a full-table scan per published event) is skipped entirely.
        if !self.service.has_enabled() {
            return;
        }
        let Some(payload) = serialize_event(event) else {
            return;
        };
        // Serialize once per event so each delivery task clones the JSON string instead of
        // re-running serde inside reqwest's `json` call.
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
            // Fire-and-forget: `deliver` contains its own errors (bounded retry, logged) and
            // has no panicking paths, so the handle is dropped deliberately.
            tokio::spawn(async move {
                service.deliver(&config, &json).await;
            });
        }
    }
}
