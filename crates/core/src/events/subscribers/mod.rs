//! Event-bus subscribers beyond logging, registered alongside
//! [`LoggingSubscriber`]. Each contains its own errors: a failing subscriber
//! must never break the scan/enrichment that published the event.

mod activity_feed;
mod serialization;
mod sse;
mod webhook;

pub use activity_feed::ActivityFeedSubscriber;
pub use serialization::serialize_event;
pub use sse::{SSE_CHANNEL_CAPACITY, SseSubscriber};
pub use webhook::WebhookSubscriber;
