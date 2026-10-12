//! WriteActor handlers — client devices.

use super::*;

impl WriteActor {
    /// Merge `from` into `into` atomically: re-point the source's sessions,
    /// flatten any device already merged into the source (so a merge chain
    /// never outlives the merge), mark the source merged, and advance the
    /// target's `last_seen_at`. One command → one savepoint, so a failure
    /// cannot leave sessions on a device that is still presented as live.
    ///
    /// Returns the number of sessions re-pointed.
    pub(super) async fn execute_merge_devices(
        &mut self,
        from: &DeviceId,
        into: &DeviceId,
        last_seen_at: i64,
        now: i64,
    ) -> Result<u64, WriteError> {
        let sessions = sqlx::query("UPDATE sessions SET device_id = ?1 WHERE device_id = ?2")
            .bind(into)
            .bind(from)
            .execute(&mut self.conn)
            .await?;
        sqlx::query(
            "UPDATE devices SET merged_into_id = ?1, updated_at = ?2 WHERE merged_into_id = ?3",
        )
        .bind(into)
        .bind(now)
        .bind(from)
        .execute(&mut self.conn)
        .await?;
        sqlx::query("UPDATE devices SET merged_into_id = ?1, updated_at = ?2 WHERE id = ?3")
            .bind(into)
            .bind(now)
            .bind(from)
            .execute(&mut self.conn)
            .await?;
        sqlx::query("UPDATE devices SET last_seen_at = ?1, updated_at = ?2 WHERE id = ?3")
            .bind(last_seen_at)
            .bind(now)
            .bind(into)
            .execute(&mut self.conn)
            .await?;
        Ok(sessions.rows_affected())
    }

    /// Revoke a device: end every session on it, then delete the device and
    /// every device merged into it. One command → one savepoint, so an emptied
    /// device can never be left behind by a partial failure. Returns the number
    /// of sessions revoked.
    pub(super) async fn execute_revoke_device(&mut self, id: &DeviceId) -> Result<u64, WriteError> {
        let sessions = sqlx::query("DELETE FROM sessions WHERE device_id = ?1")
            .bind(id)
            .execute(&mut self.conn)
            .await?;
        sqlx::query("DELETE FROM devices WHERE id = ?1 OR merged_into_id = ?1")
            .bind(id)
            .execute(&mut self.conn)
            .await?;
        Ok(sessions.rows_affected())
    }
}
