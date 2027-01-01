//! Activity-feed service — persistence for the bounded, queryable log of recent
//! domain events.
//!
//! Writes come from the subscriber, reads from the API; `prune_expired` enforces retention.

use crate::config::find_setting_def;
use crate::config_store::ConfigStore;
use crate::util;
use crate::{ActivityFeedId, UserId};
use mariner_db::models::ModelError;
use mariner_db::models::activity_feed::{ActivityFeedEntry, NewActivityFeedEntry};
use sqlx::SqlitePool;
use std::sync::Arc;
use thiserror::Error;

pub const ACTIVITY_FEED_RETENTION_DAYS: i64 = 30;
/// Hard cap on stored entries: 30 days of typical volume can be exceeded in hours.
pub const ACTIVITY_FEED_MAX_ROWS: i64 = 10_000;

#[derive(Error, Debug)]
#[non_exhaustive]
pub enum ActivityFeedError {
    #[error(transparent)]
    Repository(#[from] ModelError),
}

#[derive(Clone)]
pub struct ActivityFeedService {
    pool: SqlitePool,
    retention_days: i64,
    max_rows: i64,
    /// When present, the hot `activity_feed.*` overrides are read at every prune run.
    config_store: Option<Arc<ConfigStore>>,
}

impl ActivityFeedService {
    pub fn new(pool: SqlitePool) -> Self {
        Self {
            pool,
            retention_days: ACTIVITY_FEED_RETENTION_DAYS,
            max_rows: ACTIVITY_FEED_MAX_ROWS,
            config_store: None,
        }
    }

    pub fn with_config_store(mut self, store: Arc<ConfigStore>) -> Self {
        self.config_store = Some(store);
        self
    }

    /// The retention policy right now: hot DB overrides, else construction-time values.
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

    /// Test hook: override the retention policy instead of fabricating old rows.
    pub fn with_retention(mut self, retention_days: i64, max_rows: i64) -> Self {
        self.retention_days = retention_days;
        self.max_rows = max_rows;
        self
    }

    /// Record one event; the payload is the serialized event JSON, stored verbatim.
    ///
    /// Writes bypass the WriteActor on purpose: events can fire from inside the
    /// actor's own task, where a re-entrant send would deadlock. The table is
    /// insert-only, so no update/delete races exist.
    pub async fn record(
        &self,
        event_name: &str,
        payload: &serde_json::Value,
    ) -> Result<(), ActivityFeedError> {
        // Extract the owning user so standard users are scoped to their own activity
        // (events without a `user_id` are admin-only).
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

    /// List the most recent entries, newest first, paginated. `user_id` scopes the list
    /// to one user; `None` (admins) sees everything. Returns `(entries, total)` so
    /// handlers need no second round trip.
    pub async fn list(
        &self,
        page: u64,
        per_page: u64,
        user_id: Option<&UserId>,
    ) -> Result<(Vec<ActivityFeedEntry>, i64), ActivityFeedError> {
        let per_page = per_page.clamp(1, crate::PageWindow::MAX_LIMIT as u64);
        let offset = i64::try_from(page.saturating_mul(per_page)).unwrap_or(i64::MAX);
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

    /// Delete entries past the retention window and beyond the row cap; idempotent,
    /// so it is safe on every background tick.
    ///
    /// No transaction: each half is idempotent, so a failure in one doesn't corrupt
    /// the other and the next hourly tick retries.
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
                files_relinked: 0,
                issues: Vec::new(),
            },
        };
        service
            .record(LibraryScanned::EVENT_NAME, &payload_for(&scan))
            .await
            .unwrap();

        // A second event in the same second must still order newest-first (the id breaks ties).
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
        let data: serde_json::Value = serde_json::from_str(&entries[0].event_data).unwrap();
        assert_eq!(data["event"], StreamStarted::EVENT_NAME);
    }

    #[tokio::test]
    async fn activity_windows_clamp_before_calculating_the_offset() {
        let service = ActivityFeedService::new(test_support::test_pool().await);
        let payload = payload_for(&StreamStarted {
            user_id: crate::UserId::new(),
            item_id: crate::ItemId::new(),
            position_seconds: 0.0,
        });
        for _ in 0..101 {
            service
                .record(StreamStarted::EVENT_NAME, &payload)
                .await
                .unwrap();
        }
        for (page, size, expected) in [
            (0, 0, 1),
            (0, u64::MAX, 100),
            (1, u64::MAX, 1),
            (u64::MAX, u64::MAX, 0),
        ] {
            let (entries, total) = service.list(page, size, None).await.unwrap();
            assert_eq!(entries.len(), expected);
            assert_eq!(total, 101);
        }
    }

    #[tokio::test]
    async fn prune_expired_enforces_window_and_cap() {
        let pool = test_support::test_pool().await;
        // 1-day retention, 2-row cap — both halves testable without fabricating old timestamps.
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
