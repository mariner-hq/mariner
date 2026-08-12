use super::model::{PlaybackState, UpsertPlaybackState};
use crate::domain::{ItemId, PlaybackStateId, UserId};
use crate::models::error::ModelError;
use crate::models::media_metadata::{push_content_rating_filter, push_content_rating_join};
use crate::parental::ContentRestriction;
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WriteCommand};
use sqlx::{QueryBuilder, Sqlite, SqlitePool};
use tokio::sync::oneshot;

/// Upsert a playback position for a (user, item) pair — MAR-025.
///
/// Exactly one row per pair: a fresh insert when none exists, otherwise the
/// position, duration, completion flag, and `updated_at` are replaced in
/// place (the original `created_at` is preserved). The write goes through the
/// WriteActor; since the actor returns `rows_affected` rather than the row, the
/// result is read back from the pool so callers get the preserved `created_at`.
///
/// Returns `DatabaseError` if the user or media item does not exist — a
/// FOREIGN KEY constraint violation surfaces as a database error, matching
/// `favorite::add` (MAR-022).
pub async fn upsert(
    pool: &SqlitePool,
    write_actor: &WriteActorHandle,
    params: &UpsertPlaybackState,
) -> Result<PlaybackState, ModelError> {
    let completed: i64 = if params.completed { 1 } else { 0 };

    let id = PlaybackStateId::new();

    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::GenericUpsert {
            table: TableName::PlaybackState,
            columns: vec![
                "id",
                "user_id",
                "media_item_id",
                "position_seconds",
                "duration_seconds",
                "completed",
                "created_at",
                "updated_at",
            ],
            values: vec![
                SqlValue::text(id.to_string()),
                SqlValue::text(params.user_id.to_string()),
                SqlValue::text(params.media_item_id.to_string()),
                SqlValue::real(params.position_seconds),
                SqlValue::real(params.duration_seconds),
                SqlValue::integer(completed),
                SqlValue::integer(params.updated_at),
                SqlValue::integer(params.updated_at),
            ],
            conflict_columns: vec!["user_id", "media_item_id"],
            update_columns: vec![
                "position_seconds",
                "duration_seconds",
                "completed",
                "updated_at",
            ],
            reply: tx,
        })
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    rx.await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    find_by_user_and_item(pool, params.user_id.clone(), params.media_item_id.clone())
        .await?
        .ok_or_else(|| {
            ModelError::PlaybackStateNotFound(format!(
                "user {}, item {}",
                params.user_id, params.media_item_id
            ))
        })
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
/// `restriction` (MAR-034) excludes restricted items at the query layer.
pub async fn find_continue_watching(
    pool: &SqlitePool,
    user_id: UserId,
    ignore_floor: f64,
    restriction: Option<&ContentRestriction>,
) -> Result<Vec<PlaybackState>, ModelError> {
    let mut builder = QueryBuilder::<Sqlite>::new(
        "SELECT ps.id, ps.user_id, ps.media_item_id, ps.position_seconds, \
                    ps.duration_seconds, ps.completed, ps.created_at, ps.updated_at \
         FROM playback_state ps",
    );
    push_content_rating_join(&mut builder, restriction, "ps.media_item_id");
    builder.push(" WHERE ps.user_id = ");
    builder.push_bind(user_id);
    builder.push(" AND ps.completed = 0 AND ps.position_seconds >= ");
    builder.push_bind(ignore_floor);
    builder.push(" * ps.duration_seconds");
    push_content_rating_filter(&mut builder, restriction);
    // `ps.id DESC` relies on UUID v7 time-ordering to list newest-first
    // within the same `updated_at` second (ADR-030 decision 6).
    builder.push(" ORDER BY ps.updated_at DESC, ps.id DESC");

    builder
        .build_query_as::<PlaybackState>()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}
