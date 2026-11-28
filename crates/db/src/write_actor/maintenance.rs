//! WriteActor handlers — database housekeeping.

use super::*;

impl WriteActor {
    /// Refresh SQLite query-planner statistics (`PRAGMA optimize`). SQLite
    /// recommends running this periodically: it analyses only the tables whose
    /// contents changed enough to matter and does nothing when little changed,
    /// keeping query plans from degrading as the library grows. Runs on the
    /// actor's connection (the single writer) so it never races a domain write.
    pub(super) async fn execute_optimize_database(&mut self) -> Result<u64, WriteError> {
        sqlx::query("PRAGMA optimize")
            .execute(&mut self.conn)
            .await?;
        Ok(1)
    }

    /// Clear the parked reason on every queued job of one kind in one UPDATE.
    pub(super) async fn execute_clear_waiting_reason(
        &mut self,
        kind: &str,
        now: i64,
    ) -> Result<u64, WriteError> {
        let result = sqlx::query(
            "UPDATE jobs SET waiting_reason = NULL, updated_at = ?2 \
             WHERE kind = ?1 AND status = 'queued' AND waiting_reason IS NOT NULL",
        )
        .bind(kind)
        .bind(now)
        .execute(&mut self.conn)
        .await?;
        Ok(result.rows_affected())
    }

    /// Delete terminal jobs older than `before` that no download references.
    pub(super) async fn execute_prune_jobs_before(
        &mut self,
        before: i64,
        limit: i64,
    ) -> Result<u64, WriteError> {
        let result = sqlx::query(
            "DELETE FROM jobs WHERE id IN (\
                 SELECT id FROM jobs \
                 WHERE status IN ('succeeded', 'failed', 'cancelled') \
                 AND finished_at IS NOT NULL AND finished_at < ?1 \
                 AND NOT EXISTS (SELECT 1 FROM downloads d WHERE d.job_id = jobs.id) \
                 ORDER BY finished_at ASC LIMIT ?2)",
        )
        .bind(before)
        .bind(limit.clamp(1, 1_000))
        .execute(&mut self.conn)
        .await?;
        Ok(result.rows_affected())
    }

    /// Keep only the newest `keep` runs of one job.
    pub(super) async fn execute_prune_job_runs(
        &mut self,
        job_id: &str,
        keep: i64,
    ) -> Result<u64, WriteError> {
        let result = sqlx::query(
            "DELETE FROM job_runs WHERE job_id = ?1 AND id NOT IN \
                 (SELECT id FROM job_runs WHERE job_id = ?1 \
                  ORDER BY started_at DESC, id DESC LIMIT ?2)",
        )
        .bind(job_id)
        .bind(keep.max(1))
        .execute(&mut self.conn)
        .await?;
        Ok(result.rows_affected())
    }
}
