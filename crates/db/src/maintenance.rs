//! Periodic database maintenance.

use crate::models::error::ModelError;
use crate::write_actor::{WriteActorHandle, WriteCommand};
use tokio::sync::oneshot;

/// Refresh SQLite query-planner statistics through the single writer.
pub async fn optimize(write_actor: &WriteActorHandle) -> Result<(), ModelError> {
    let (tx, rx) = oneshot::channel();
    write_actor
        .send_low(WriteCommand::OptimizeDatabase { reply: tx })
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    rx.await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::test_db;

    #[tokio::test]
    async fn optimize_runs_against_a_fresh_database() {
        let db = test_db().await;
        optimize(&db.handle).await.expect("optimize");
    }
}
