//! Server-wide setup, independent of registration and viewer preferences.
use crate::{WriteActorHandle, services::ServiceError, util};
use mariner_db::models::{installation, library};
use sqlx::SqlitePool;

#[derive(Clone)]
pub struct InstallationService {
    pool: SqlitePool,
    writer: Option<WriteActorHandle>,
}

pub struct SetupStatus {
    pub setup_completed: bool,
    pub has_libraries: bool,
}

impl InstallationService {
    pub fn new(pool: SqlitePool, writer: Option<WriteActorHandle>) -> Self {
        Self { pool, writer }
    }

    pub async fn setup_status(&self) -> Result<SetupStatus, ServiceError> {
        Ok(SetupStatus {
            setup_completed: installation::completed_at(&self.pool).await?.is_some(),
            has_libraries: library::count(&self.pool).await? > 0,
        })
    }

    pub async fn complete_setup(&self) -> Result<(), ServiceError> {
        let writer = self
            .writer
            .as_ref()
            .ok_or(ServiceError::WriteActorNotConfigured)?;
        Ok(installation::complete_setup(writer, util::now_secs()?).await?)
    }
}
