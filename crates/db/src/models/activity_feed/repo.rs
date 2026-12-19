//! Repository functions for the `activity_feed` table; callers never write SQL
//! directly.

use super::model::{ActivityFeedEntry, NewActivityFeedEntry};
use crate::models::error::ModelError;
use crate::{ActivityFeedId, UserId};
use sqlx::Sqlite;

pub async fn insert(
    executor: impl sqlx::Executor<'_, Database = Sqlite>,
    entry: &NewActivityFeedEntry,
) -> Result<ActivityFeedEntry, ModelError> {
    sqlx::query_as!(
        ActivityFeedEntry,
        "INSERT INTO activity_feed (id, event_name, event_data, created_at, user_id) \
         VALUES (?1, ?2, ?3, ?4, ?5) \
         RETURNING id AS \"id!: ActivityFeedId\", \
                   event_name AS \"event_name!: String\", \
                   event_data AS \"event_data!: String\", \
                   created_at AS \"created_at!: i64\", \
                   user_id AS \"user_id?: String\"",
        &entry.id,
        &entry.event_name,
        &entry.event_data,
        entry.created_at,
        &entry.user_id
    )
    .fetch_one(executor)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// `user_id` scopes the listing to one user's activity; admins pass `None` to
/// see everything, including system events.
pub async fn find_recent(
    executor: impl sqlx::Executor<'_, Database = Sqlite>,
    offset: i64,
    limit: i64,
    user_id: Option<&UserId>,
) -> Result<Vec<ActivityFeedEntry>, ModelError> {
    let mut builder = sqlx::QueryBuilder::<Sqlite>::new(
        "SELECT id, event_name, event_data, created_at, user_id \
         FROM activity_feed",
    );
    if let Some(user_id) = user_id {
        builder.push(" WHERE user_id = ");
        builder.push_bind(user_id.to_string());
    }
    builder.push(" ORDER BY created_at DESC, id DESC LIMIT ");
    builder.push_bind(limit);
    builder.push(" OFFSET ");
    builder.push_bind(offset);
    builder
        .build_query_as::<ActivityFeedEntry>()
        .fetch_all(executor)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// `user_id` scopes the count the same way as [`find_recent`].
pub async fn count(
    executor: impl sqlx::Executor<'_, Database = Sqlite>,
    user_id: Option<&UserId>,
) -> Result<i64, ModelError> {
    let row = if let Some(user_id) = user_id {
        sqlx::query_scalar!(
            "SELECT COUNT(*) AS \"count!: i64\" FROM activity_feed WHERE user_id = ?1",
            user_id.to_string()
        )
        .fetch_one(executor)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?
    } else {
        sqlx::query_scalar!("SELECT COUNT(*) AS \"count!: i64\" FROM activity_feed")
            .fetch_one(executor)
            .await
            .map_err(|e| ModelError::DatabaseError(e.to_string()))?
    };
    Ok(row)
}

/// The retention-window half of the prune policy.
pub async fn delete_older_than(
    executor: impl sqlx::Executor<'_, Database = Sqlite>,
    cutoff: i64,
) -> Result<i64, ModelError> {
    let result = sqlx::query!("DELETE FROM activity_feed WHERE created_at < ?1", cutoff)
        .execute(executor)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(result.rows_affected() as i64)
}

/// The hard-cap half of the prune policy.
pub async fn delete_beyond_newest(
    executor: impl sqlx::Executor<'_, Database = Sqlite>,
    keep: i64,
) -> Result<i64, ModelError> {
    let result = sqlx::query!(
        "DELETE FROM activity_feed
         WHERE id NOT IN (
             SELECT id FROM activity_feed
             ORDER BY created_at DESC, id DESC
             LIMIT ?1
         )",
        keep
    )
    .execute(executor)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(result.rows_affected() as i64)
}
