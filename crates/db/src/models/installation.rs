//! Installation facts survive account and library deletion.
use crate::models::error::ModelError;
use crate::write_actor::{WriteActorHandle, WriteCommand};
use sqlx::SqlitePool;
use tokio::sync::oneshot;

pub async fn completed_at(pool: &SqlitePool) -> Result<Option<i64>, ModelError> {
    Ok(
        sqlx::query_scalar!(
            "SELECT setup_completed_at FROM installation_state WHERE id = 'server'"
        )
        .fetch_one(pool)
        .await?,
    )
}

pub async fn complete_setup(writer: &WriteActorHandle, now: i64) -> Result<(), ModelError> {
    let (reply, result) = oneshot::channel();
    writer
        .send_high(WriteCommand::CompleteSetup { now, reply })
        .await?;
    result
        .await
        .map_err(|_| ModelError::WriteUnavailable("write actor stopped".into()))??;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn repeated_completion_preserves_the_first_timestamp() {
        let db = crate::test_support::test_db().await;
        assert_eq!(completed_at(&db.pool).await.unwrap(), None);
        complete_setup(&db.handle, 100).await.unwrap();
        complete_setup(&db.handle, 200).await.unwrap();
        assert_eq!(completed_at(&db.pool).await.unwrap(), Some(100));
    }
}
