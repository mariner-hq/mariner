//! Periodic database housekeeping.

use crate::services::ServiceError;
use mariner_db::write_actor::WriteActorHandle;
use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct DbMaintenance {
    write_actor: WriteActorHandle,
    pub(super) restore_paths: Option<(PathBuf, PathBuf)>,
}

impl DbMaintenance {
    pub fn new(write_actor: WriteActorHandle) -> Self {
        Self {
            write_actor,
            restore_paths: None,
        }
    }

    pub fn with_restore_cleanup(mut self, database: PathBuf, backups: PathBuf) -> Self {
        self.restore_paths = Some((database, backups));
        self
    }

    /// Refresh SQLite query-planner statistics.
    pub async fn run(&self) -> Result<(), ServiceError> {
        Ok(mariner_db::maintenance::optimize(&self.write_actor).await?)
    }
}
