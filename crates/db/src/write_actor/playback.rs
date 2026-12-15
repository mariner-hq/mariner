//! WriteActor handlers — playback state.

use super::*;

impl WriteActor {
    /// One statement, so a concurrent position update can never clobber a
    /// completion or its `play_count` increment (a repository read-modify-write
    /// could). `play_count` increments only when a completion lands on a row not
    /// already completed, and a fresh row inserts with `play_count = completed`.
    pub(super) async fn execute_upsert_playback_state(
        &mut self,
        id: &PlaybackStateId,
        params: &UpsertPlaybackState,
    ) -> Result<u64, WriteError> {
        // Bound once and reused for `play_count` on insert. `Preserve` inserts a
        // fresh row as not completed and keeps an existing row's completion.
        let completed = match params.completion {
            CompletionUpdate::Set(completed) => i64::from(completed),
            CompletionUpdate::Preserve => 0,
        };
        let preserve_completed = matches!(params.completion, CompletionUpdate::Preserve);
        let r = sqlx::query(
            "INSERT INTO playback_state \
                 (id, user_id, media_item_id, position_seconds, duration_seconds, \
                  completed, play_count, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6, ?7, ?7) \
             ON CONFLICT(user_id, media_item_id) DO UPDATE SET \
                 position_seconds = excluded.position_seconds, \
                 duration_seconds = excluded.duration_seconds, \
                 play_count = playback_state.play_count + \
                     CASE WHEN excluded.completed = 1 AND playback_state.completed = 0 \
                          THEN 1 ELSE 0 END, \
                 completed = CASE WHEN ?8 THEN playback_state.completed \
                                  ELSE excluded.completed END, \
                 updated_at = excluded.updated_at",
        )
        .bind(id)
        .bind(&params.user_id)
        .bind(&params.media_item_id)
        .bind(params.position_seconds)
        .bind(params.duration_seconds)
        .bind(completed)
        .bind(params.updated_at)
        .bind(preserve_completed)
        .execute(&mut self.conn)
        .await?;
        Ok(r.rows_affected())
    }
}
