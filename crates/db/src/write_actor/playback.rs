//! WriteActor handlers — playback state.

use super::*;
use crate::models::playback_state::{PlaybackChange, PlaybackMutation};

impl WriteActor {
    /// BEGIN IMMEDIATE and the command savepoint cover comparison, triggers,
    /// and receipt. A losing writer never modifies the previous receipt.
    pub(super) async fn execute_compare_playback(
        &mut self,
        mutation: &PlaybackMutation,
    ) -> Result<u64, WriteError> {
        let (user, item) = match &mutation.change {
            PlaybackChange::Save { params, .. } => (&params.user_id, &params.media_item_id),
            PlaybackChange::Reset(user, item) => (user, item),
        };
        let revision = sqlx::query_scalar::<_, i64>(
            "SELECT revision FROM playback_sync WHERE user_id = ? AND media_item_id = ?",
        )
        .bind(user)
        .bind(item)
        .fetch_optional(&mut self.conn)
        .await?
        .unwrap_or(0);
        if revision != mutation.expected_revision {
            return Ok(0);
        }
        match &mutation.change {
            PlaybackChange::Save { params, replay } => {
                self.execute_upsert_playback_state(&PlaybackStateId::new(), params, *replay)
                    .await?;
            }
            PlaybackChange::Reset(..) => {
                // Reset only current progress. Even a repeated reset advances
                // the fence once, without recording a new viewing or activity.
                let cleared = sqlx::query(
                    "UPDATE playback_state SET has_progress = 0, completed = 0, \
                     position_seconds = 0, duration_seconds = 0 \
                     WHERE user_id = ? AND media_item_id = ?",
                )
                .bind(user)
                .bind(item)
                .execute(&mut self.conn)
                .await?;
                if cleared.rows_affected() == 0 {
                    // A virgin item or an older tombstone has no row to update.
                    sqlx::query(
                        "INSERT INTO playback_sync (user_id, media_item_id, revision) \
                         VALUES (?, ?, 1) ON CONFLICT(user_id, media_item_id) \
                         DO UPDATE SET revision = revision + 1, receipt = NULL",
                    )
                    .bind(user)
                    .bind(item)
                    .execute(&mut self.conn)
                    .await?;
                }
            }
        }
        // Server-owned checkpoints need only the fence; triggers already
        // cleared the previous client's retry identity.
        let Some(receipt) = &mutation.receipt else {
            return Ok(1);
        };
        let saved = sqlx::query(
            "UPDATE playback_sync SET receipt = ? WHERE user_id = ? AND media_item_id = ?",
        )
        .bind(receipt)
        .bind(user)
        .bind(item)
        .execute(&mut self.conn)
        .await?;
        if saved.rows_affected() != 1 {
            return Err(WriteError::InvalidCommand("missing playback fence".into()));
        }
        Ok(1)
    }

    /// One statement, so a concurrent position update can never clobber a
    /// completion or its `play_count` increment (a repository read-modify-write
    /// could). `play_count` increments only when a completion lands on a row not
    /// already completed or an explicit offline replay coalesces to completion.
    pub(super) async fn execute_upsert_playback_state(
        &mut self,
        id: &PlaybackStateId,
        params: &UpsertPlaybackState,
        replay: bool,
    ) -> Result<PlaybackState, WriteError> {
        // Bound once and reused for `play_count` on insert. `Preserve` inserts a
        // fresh row as not completed and keeps an existing row's completion.
        let completed = match params.completion {
            CompletionUpdate::Set(completed) => i64::from(completed),
            CompletionUpdate::Preserve => 0,
        };
        let preserve_completed = matches!(params.completion, CompletionUpdate::Preserve);
        // A later reset (even in this actor batch) cannot change our response.
        let state = sqlx::query_as::<_, PlaybackState>(
            "INSERT INTO playback_state \
                 (id, user_id, media_item_id, position_seconds, duration_seconds, \
                  completed, play_count, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6, ?7, ?7) \
             ON CONFLICT(user_id, media_item_id) DO UPDATE SET \
                 has_progress = 1, \
                 created_at = CASE WHEN playback_state.has_progress = 0 THEN excluded.created_at \
                                   ELSE playback_state.created_at END, \
                 position_seconds = excluded.position_seconds, \
                 duration_seconds = excluded.duration_seconds, \
                 play_count = playback_state.play_count + \
                     CASE WHEN excluded.completed = 1 AND (playback_state.completed = 0 OR ?9) \
                          THEN 1 ELSE 0 END, \
                 completed = CASE WHEN ?8 THEN playback_state.completed \
                                  ELSE excluded.completed END, \
                 updated_at = excluded.updated_at \
             RETURNING id, user_id, media_item_id, position_seconds, duration_seconds, \
                       completed, play_count, created_at, updated_at",
        )
        .bind(id)
        .bind(&params.user_id)
        .bind(&params.media_item_id)
        .bind(params.position_seconds)
        .bind(params.duration_seconds)
        .bind(completed)
        .bind(params.updated_at)
        .bind(preserve_completed)
        .bind(replay)
        .fetch_one(&mut self.conn)
        .await?;
        Ok(state)
    }
}
