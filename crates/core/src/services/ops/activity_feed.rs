//! Activity-feed service — persistence for the bounded, queryable log of
//! recent domain events.
//!
//! Writes come from the [`ActivityFeedSubscriber`](crate::event_subscribers::ActivityFeedSubscriber);
//! reads come from the API. Retention is enforced by `prune_expired`, driven
//! by the background task in the binary crate; the retention window and row
//! cap are stated explicitly as constants below.

use crate::config::find_setting_def;
use crate::config_store::ConfigStore;
use crate::util;
use crate::{ActivityFeedId, UserId};
use mariner_db::models::activity_feed::{ActivityFeedEntry, NewActivityFeedEntry};
use mariner_db::models::ModelError;
use sqlx::SqlitePool;
use std::sync::Arc;
use thiserror::Error;

/// Default retention window for feed entries (days).
pub const ACTIVITY_FEED_RETENTION_DAYS: i64 = 30;
/// Hard cap on stored feed entries — the retention window alone is not enough
/// for a busy server (a scan-heavy night can exceed 30 days of typical volume
/// in hours).
pub const ACTIVITY_FEED_MAX_ROWS: i64 = 10_000;

/// Errors from the activity-feed service.
#[derive(Error, Debug)]
#[non_exhaustive]
pub enum ActivityFeedError {
    /// A repository error surfaced by the underlying query.
    #[error(transparent)]
    Repository(#[from] ModelError),
}

/// Persists and queries activity-feed entries.
#[derive(Clone)]
pub struct ActivityFeedService {
    pool: SqlitePool,
    retention_days: i64,
    max_rows: i64,
    /// Runtime config store — when present, the hot `activity_feed.*`
    /// overrides are read at every prune run.
    config_store: Option<Arc<ConfigStore>>,
}

impl ActivityFeedService {
    /// Create the service with the default retention window (30 days) and row
    /// cap (10 000).
    pub fn new(pool: SqlitePool) -> Self {
        Self {
            pool,
            retention_days: ACTIVITY_FEED_RETENTION_DAYS,
            max_rows: ACTIVITY_FEED_MAX_ROWS,
            config_store: None,
        }
    }

    /// Attach the runtime config store — enables the hot retention overrides.
    /// Called from the binary crate.
    pub fn with_config_store(mut self, store: Arc<ConfigStore>) -> Self {
        self.config_store = Some(store);
        self
    }

    /// The effective retention policy at this moment: the hot DB overrides
    /// when present, otherwise the construction-time values.
    fn current_policy(&self) -> (i64, i64) {
        if let Some(store) = &self.config_store {
            let retention = find_setting_def("activity_feed.retention_days")
                .and_then(|d| store.get(d).as_u64())
                .map(|v| v as i64);
            let max_rows = find_setting_def("activity_feed.max_rows")
                .and_then(|d| store.get(d).as_u64())
                .map(|v| v as i64);
            if retention.is_some() || max_rows.is_some() {
                return (
                    retention.unwrap_or(self.retention_days),
                    max_rows.unwrap_or(self.max_rows),
                );
            }
        }
        (self.retention_days, self.max_rows)
    }

    /// Override the retention policy — used by tests to exercise pruning
    /// without fabricating 30-day-old rows.
    pub fn with_retention(mut self, retention_days: i64, max_rows: i64) -> Self {
        self.retention_days = retention_days;
        self.max_rows = max_rows;
        self
    }

    /// Record one event. The payload is the serialized event JSON (including
    /// its `event` field) — stored verbatim so feed consumers can reconstruct
    /// the event without re-deriving it.
    ///
    /// Deliberate single-writer exception: this append-only log writes
    /// directly through the pool rather than the WriteActor, because events
    /// can fire from inside the actor's own task (a re-entrant send would
    /// deadlock). The table is insert-only — no update/delete races exist.
    pub async fn record(
        &self,
        event_name: &str,
        payload: &serde_json::Value,
    ) -> Result<(), ActivityFeedError> {
        // Extract the owning user from the payload so standard users can be
        // scoped to their own activity (events without a `user_id` — scans,
        // system — are visible to admins only).
        let user_id = payload
            .get("user_id")
            .and_then(|v| v.as_str())
            .map(str::to_owned);
        let entry = NewActivityFeedEntry {
            id: ActivityFeedId::new(),
            event_name: event_name.to_owned(),
            event_data: payload.to_string(),
            created_at: util::now_secs()?,
            user_id,
        };
        mariner_db::models::activity_feed::insert(&self.pool, &entry).await?;
        Ok(())
    }

    /// List the most recent entries, newest first, paginated.
    ///
    /// Returns `(entries, total_count)` so handlers can build pagination
    /// metadata without a second round trip. `user_id` scopes the listing to
    /// one user's own activity — standard users pass `Some(id)`, admins `None`
    /// (they see everything, including system events).
    pub async fn list(
        &self,
        page: u64,
        per_page: u64,
        user_id: Option<&UserId>,
    ) -> Result<(Vec<ActivityFeedEntry>, i64), ActivityFeedError> {
        let offset = page.saturating_mul(per_page) as i64;
        let entries = mariner_db::models::activity_feed::find_recent(
            &self.pool,
            offset,
            per_page as i64,
            user_id,
        )
        .await?;
        let total = mariner_db::models::activity_feed::count(&self.pool, user_id).await?;
        Ok((entries, total))
    }

    /// Delete entries past the retention window and beyond the row cap.
    ///
    /// Returns the total number of rows deleted. Idempotent — safe to run on
    /// every background tick even when nothing needs pruning.
    ///
    /// No transaction: each half is idempotent and a failure on one doesn't
    /// corrupt the other. The next hourly tick retries.
    pub async fn prune_expired(&self, now: i64) -> Result<i64, ActivityFeedError> {
        let (retention_days, max_rows) = self.current_policy();
        let cutoff = now - retention_days * 86_400;
        let by_age =
            mariner_db::models::activity_feed::delete_older_than(&self.pool, cutoff).await?;
        let by_cap =
            mariner_db::models::activity_feed::delete_beyond_newest(&self.pool, max_rows).await?;
        Ok(by_age + by_cap)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event_subscribers::serialize_event;
    use crate::events::{LibraryScanned, StreamStarted};
    use crate::test_support;

    fn payload_for(event: &dyn crate::events::DomainEvent) -> serde_json::Value {
        serialize_event(event).expect("test event serializes")
    }

    #[tokio::test]
    async fn record_then_list_returns_newest_first() {
        let pool = test_support::test_pool().await;
        let service = ActivityFeedService::new(pool);

        let scan = LibraryScanned {
            library_id: crate::LibraryId::new(),
            report: crate::scanner::ScanReport {
                files_found: 1,
                files_inserted: 1,
                files_skipped: 0,
                files_updated: 0,
                files_marked_missing: 0,
                files_reappeared: 0,
                issues: Vec::new(),
            },
        };
        service
            .record(LibraryScanned::EVENT_NAME, &payload_for(&scan))
            .await
            .unwrap();

        // A second event in the same second must still order newest-first —
        // the id (UUID v7) breaks ties.
        service
            .record(
                StreamStarted::EVENT_NAME,
                &payload_for(&StreamStarted {
                    user_id: crate::UserId::new(),
                    item_id: crate::ItemId::new(),
                    position_seconds: 0.0,
                }),
            )
            .await
            .unwrap();

        let (entries, total) = service.list(0, 50, None).await.unwrap();
        assert_eq!(total, 2);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].event_name, StreamStarted::EVENT_NAME);
        assert_eq!(entries[1].event_name, LibraryScanned::EVENT_NAME);
        // The stored payload is self-describing.
        let data: serde_json::Value = serde_json::from_str(&entries[0].event_data).unwrap();
        assert_eq!(data["event"], StreamStarted::EVENT_NAME);
    }

    #[tokio::test]
    async fn prune_expired_enforces_window_and_cap() {
        let pool = test_support::test_pool().await;
        // 1-day retention, 2-row cap — makes both halves of the policy testable
        // without fabricating 30-day-old timestamps.
        let service = ActivityFeedService::new(pool).with_retention(1, 2);

        for _ in 0..4 {
            service
                .record(
                    StreamStarted::EVENT_NAME,
                    &payload_for(&StreamStarted {
                        user_id: crate::UserId::new(),
                        item_id: crate::ItemId::new(),
                        position_seconds: 0.0,
                    }),
                )
                .await
                .unwrap();
        }

        // Backdate all rows beyond the 1-day window, then prune.
        sqlx::query("UPDATE activity_feed SET created_at = ?1")
            .bind(test_support::now_secs() - 2 * 86_400)
            .execute(&service.pool)
            .await
            .unwrap();
        let deleted = service
            .prune_expired(test_support::now_secs())
            .await
            .unwrap();
        assert_eq!(deleted, 4, "window alone prunes all four");

        // Now test the cap in isolation: insert 4 fresh rows, prune with a
        // far-future cutoff so the window deletes nothing.
        for _ in 0..4 {
            service
                .record(
                    StreamStarted::EVENT_NAME,
                    &payload_for(&StreamStarted {
                        user_id: crate::UserId::new(),
                        item_id: crate::ItemId::new(),
                        position_seconds: 0.0,
                    }),
                )
                .await
                .unwrap();
        }
        let deleted = service
            .prune_expired(test_support::now_secs() + 86_400)
            .await
            .unwrap();
        assert_eq!(deleted, 2, "cap keeps only the newest two rows");
        let (entries, total) = service.list(0, 10, None).await.unwrap();
        assert_eq!(total, 2);
        assert_eq!(entries.len(), 2);
    }
}
