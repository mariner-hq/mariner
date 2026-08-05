/// A persisted record of one domain event (MAR-048).
///
/// Append-only: rows are created by the activity-feed subscriber and pruned
/// by the background retention task; no in-place updates ever happen.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct ActivityFeedEntry {
    pub id: crate::ActivityFeedId,
    /// The event's stable name (e.g. `library.scanned`).
    pub event_name: String,
    /// The JSON-serialized event, including its `event` field.
    pub event_data: String,
    /// Unix time in seconds when the event was recorded.
    pub created_at: i64,
}

/// Input for inserting a new activity-feed entry.
#[derive(Debug, Clone)]
pub struct NewActivityFeedEntry {
    pub id: crate::ActivityFeedId,
    pub event_name: String,
    pub event_data: String,
    pub created_at: i64,
}
