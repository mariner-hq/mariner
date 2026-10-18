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
}
