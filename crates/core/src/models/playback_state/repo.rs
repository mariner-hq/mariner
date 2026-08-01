use super::model::{PlaybackState, UpsertPlaybackState};
use crate::domain::{ItemId, UserId};
use crate::models::error::ModelError;
use sqlx::SqlitePool;

/// Upsert a playback position for a (user, item) pair — MAR-025.
///
/// Exactly one row per pair: a fresh insert when none exists, otherwise the
/// position, duration, completion flag, and `updated_at` are replaced in
/// place (the original `created_at` is preserved). `RETURNING` yields the
/// row whether it was inserted or updated.
///
/// Returns `DatabaseError` if the user or media item does not exist — a
/// FOREIGN KEY constraint violation surfaces as a database error, matching
/// `favorite::add` (MAR-022).
pub async fn upsert(
    pool: &SqlitePool,
    params: &UpsertPlaybackState,
) -> Result<PlaybackState, ModelError> {
    let completed: i64 = if params.completed { 1 } else { 0 };

    sqlx::query_as::<_, PlaybackState>(
        "INSERT INTO playback_state \
             (user_id, media_item_id, position_seconds, duration_seconds, completed, created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6) \
         ON CONFLICT(user_id, media_item_id) DO UPDATE SET \
             position_seconds = excluded.position_seconds, \
             duration_seconds = excluded.duration_seconds, \
             completed = excluded.completed, \
             updated_at = excluded.updated_at \
         RETURNING id, user_id, media_item_id, position_seconds, duration_seconds, \
                   completed, created_at, updated_at",
    )
    .bind(params.user_id)
    .bind(params.media_item_id)
    .bind(params.position_seconds)
    .bind(params.duration_seconds)
    .bind(completed)
    .bind(params.updated_at)
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find the resume state for a (user, item) pair, if any.
///
/// The pair is unique (`UNIQUE(user_id, media_item_id)`), so this returns
/// at most one row. Streaming tasks (MAR-027) use this to tell the player
/// where to resume.
pub async fn find_by_user_and_item(
    pool: &SqlitePool,
    user_id: UserId,
    media_item_id: ItemId,
) -> Result<Option<PlaybackState>, ModelError> {
    sqlx::query_as::<_, PlaybackState>(
        "SELECT id, user_id, media_item_id, position_seconds, duration_seconds, \
                    completed, created_at, updated_at \
         FROM playback_state WHERE user_id = ?1 AND media_item_id = ?2",
    )
    .bind(user_id)
    .bind(media_item_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Continue-watching: in-progress rows (not completed) with a position at or
/// above the ignore floor, most recently updated first — MAR-025.
///
/// The floor comparison is pushed into SQL so the filter is per-row:
/// `position_seconds >= ignore_floor * duration_seconds`. `ignore_floor` is
/// the business constant from the playback service (`IGNORE_FLOOR` = 0.05);
/// the repository stays free of business decisions (ADR-022).
pub async fn find_continue_watching(
    pool: &SqlitePool,
    user_id: UserId,
    ignore_floor: f64,
) -> Result<Vec<PlaybackState>, ModelError> {
    sqlx::query_as::<_, PlaybackState>(
        "SELECT id, user_id, media_item_id, position_seconds, duration_seconds, \
                    completed, created_at, updated_at \
         FROM playback_state \
         WHERE user_id = ?1 AND completed = 0 \
           AND position_seconds >= ?2 * duration_seconds \
         ORDER BY updated_at DESC, id DESC",
    )
    .bind(user_id)
    .bind(ignore_floor)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}
