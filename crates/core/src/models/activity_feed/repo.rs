//! Repository functions for the `activity_feed` table (ADR-014).
//!
//! All typed async functions that touch this table live here — callers
//! (services, handlers) never write SQL directly.

use super::model::{ActivityFeedEntry, NewActivityFeedEntry};
use crate::models::error::ModelError;
use sqlx::Sqlite;

/// Insert a new activity-feed entry.
pub async fn insert(
    executor: impl sqlx::Executor<'_, Database = Sqlite>,
    entry: &NewActivityFeedEntry,
) -> Result<ActivityFeedEntry, ModelError> {
    sqlx::query_as::<_, ActivityFeedEntry>(
        "INSERT INTO activity_feed (id, event_name, event_data, created_at)
         VALUES (?1, ?2, ?3, ?4)
         RETURNING id, event_name, event_data, created_at",
    )
    .bind(&entry.id)
    .bind(&entry.event_name)
    .bind(&entry.event_data)
    .bind(entry.created_at)
    .fetch_one(executor)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// List the most recent entries, newest first, paginated.
///
/// `offset` is the number of rows to skip; `limit` bounds the page size.
pub async fn find_recent(
    executor: impl sqlx::Executor<'_, Database = Sqlite>,
    offset: i64,
    limit: i64,
) -> Result<Vec<ActivityFeedEntry>, ModelError> {
    sqlx::query_as::<_, ActivityFeedEntry>(
        "SELECT id, event_name, event_data, created_at
         FROM activity_feed
         ORDER BY created_at DESC, id DESC
         LIMIT ?1 OFFSET ?2",
    )
    .bind(limit)
    .bind(offset)
    .fetch_all(executor)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Total number of entries (for pagination metadata).
pub async fn count(
    executor: impl sqlx::Executor<'_, Database = Sqlite>,
) -> Result<i64, ModelError> {
    let row = sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM activity_feed")
        .fetch_one(executor)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row)
}

/// Delete entries older than `cutoff` (unix seconds) — the retention-window
/// half of the prune policy. Returns the number of rows deleted.
pub async fn delete_older_than(
    executor: impl sqlx::Executor<'_, Database = Sqlite>,
    cutoff: i64,
) -> Result<i64, ModelError> {
    let result = sqlx::query("DELETE FROM activity_feed WHERE created_at < ?1")
        .bind(cutoff)
        .execute(executor)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(result.rows_affected() as i64)
}

/// Delete every row beyond the newest `keep` — the hard-cap half of the
/// prune policy. Returns the number of rows deleted.
pub async fn delete_beyond_newest(
    executor: impl sqlx::Executor<'_, Database = Sqlite>,
    keep: i64,
) -> Result<i64, ModelError> {
    let result = sqlx::query(
        "DELETE FROM activity_feed
         WHERE id NOT IN (
             SELECT id FROM activity_feed
             ORDER BY created_at DESC, id DESC
             LIMIT ?1
         )",
    )
    .bind(keep)
    .execute(executor)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(result.rows_affected() as i64)
}
