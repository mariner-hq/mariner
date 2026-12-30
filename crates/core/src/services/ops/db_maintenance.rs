//! Periodic database housekeeping.

use crate::services::ServiceError;
use mariner_db::write_actor::WriteActorHandle;

#[derive(Debug, Clone)]
pub struct DbMaintenance {
    write_actor: WriteActorHandle,
}

impl DbMaintenance {
    pub fn new(write_actor: WriteActorHandle) -> Self {
        Self { write_actor }
    }

    /// Refresh SQLite query-planner statistics.
    pub async fn run(&self) -> Result<(), ServiceError> {
        Ok(mariner_db::maintenance::optimize(&self.write_actor).await?)
    }
}
