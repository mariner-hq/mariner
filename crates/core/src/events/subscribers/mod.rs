//! Event-bus subscribers beyond logging.
//!
//! All three subscribers attach to the existing [`EventBus`](crate::events::EventBus)
//! and are registered in the binary crate alongside [`LoggingSubscriber`]
//! (which lives in the API crate). Each subscriber contains its own errors —
//! a failing subscriber must never break the scan/enrichment that published
//! the event.

mod activity_feed;
mod serialization;
mod sse;
mod webhook;

pub use activity_feed::ActivityFeedSubscriber;
pub use serialization::serialize_event;
pub use sse::{SseSubscriber, SSE_CHANNEL_CAPACITY};
pub use webhook::WebhookSubscriber;
