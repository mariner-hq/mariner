/// Append-only: rows are created by the subscriber and pruned by the retention
/// task, never updated in place.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct ActivityFeedEntry {
    pub id: crate::ActivityFeedId,
    pub event_name: String,
    pub event_data: String,
    pub created_at: i64,
    /// `NULL` for system events. Extracted from the payload at insert time so
    /// standard users can be scoped to their own activity.
    pub user_id: Option<String>,
}

#[derive(Debug, Clone)]
pub struct NewActivityFeedEntry {
    pub id: crate::ActivityFeedId,
    pub event_name: String,
    pub event_data: String,
    pub created_at: i64,
    pub user_id: Option<String>,
}
