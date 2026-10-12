//! WriteActor handlers — playback state.

use super::*;

impl WriteActor {
    /// Atomic playback-position upsert that also maintains the
    /// completed-viewing counter.
    ///
    /// One statement, so a concurrent position update can never clobber a
    /// completion or its `play_count` increment (a read-modify-write in the
    /// repository could). `play_count` increments exactly when a completion
    /// lands on a row that was not already completed, and a fresh row inserts
    /// with `play_count = completed` (so a first-watch completion is 1 and an
    /// in-progress insert is 0). A duplicate end-of-item report while still
    /// completed leaves the counter untouched.
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn execute_upsert_playback_state(
        &mut self,
        id: &PlaybackStateId,
        user_id: &UserId,
        media_item_id: &ItemId,
        position_seconds: f64,
        duration_seconds: f64,
        completed: bool,
        updated_at: i64,
    ) -> Result<u64, WriteError> {
        // Bound once and reused for `play_count` on insert and `updated_at` /
        // `created_at`.
        let completed = i64::from(completed);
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
                 completed = excluded.completed, \
                 updated_at = excluded.updated_at",
        )
        .bind(id)
        .bind(user_id)
        .bind(media_item_id)
        .bind(position_seconds)
        .bind(duration_seconds)
        .bind(completed)
        .bind(updated_at)
        .execute(&mut self.conn)
        .await?;
        Ok(r.rows_affected())
    }
}
