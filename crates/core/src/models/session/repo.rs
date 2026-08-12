//! Session repository — typed database access for the sessions table (MAR-032).

use super::model::{NewSession, Session};
use crate::domain::UserId;
use crate::models::error::ModelError;
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WriteCommand};
use sqlx::SqlitePool;
use tokio::sync::oneshot;

/// Insert a new session. The token must be unique (PRIMARY KEY in the table).
/// New sessions never carry a PIN override (MAR-034) — the column defaults
/// to NULL and is only set by [`activate_pin_override`].
pub async fn insert(
    write_actor: &WriteActorHandle,
    new: &NewSession,
) -> Result<Session, ModelError> {
    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::GenericInsert {
            table: TableName::Sessions,
            columns: vec!["token", "user_id", "created_at", "expires_at"],
            values: vec![
                SqlValue::text(&new.token),
                SqlValue::text(new.user_id.to_string()),
                SqlValue::integer(new.created_at),
                SqlValue::integer(new.expires_at),
            ],
            reply: tx,
        })
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    rx.await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(Session {
        token: new.token.clone(),
        user_id: new.user_id.clone(),
        created_at: new.created_at,
        expires_at: new.expires_at,
        pin_override_expires_at: None,
    })
}

/// Find a session by its token. Returns `Ok(None)` if the session does not
/// exist or has expired — callers should treat both cases the same way.
pub async fn find_by_token(pool: &SqlitePool, token: &str) -> Result<Option<Session>, ModelError> {
    sqlx::query_as::<_, SessionRow>(
        "SELECT token, user_id, created_at, expires_at, pin_override_expires_at \
         FROM sessions WHERE token = ?1 AND expires_at > unixepoch()",
    )
    .bind(token)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
    .map(|opt| opt.map(|r| r.into()))
}

/// Activate the session-scoped PIN override (MAR-034): `pin_override_expires_at`
/// is set to the session's own `expires_at`, so the override lasts for the
/// remainder of the session and dies with it.
///
/// Returns the override expiry timestamp, or `InvalidCredentials` when the
/// session is missing or already expired.
pub async fn activate_pin_override(
    pool: &SqlitePool,
    write_actor: &WriteActorHandle,
    token: &str,
) -> Result<i64, ModelError> {
    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::ActivatePinOverride {
            token: token.to_owned(),
            reply: tx,
        })
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    let rows = rx
        .await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    if rows == 0 {
        return Err(ModelError::InvalidCredentials);
    }

    // Read back the updated row — the actor returns rows_affected, not the
    // new `pin_override_expires_at` value.
    let session = find_by_token(pool, token)
        .await?
        .ok_or(ModelError::InvalidCredentials)?;
    session
        .pin_override_expires_at
        .ok_or(ModelError::InvalidCredentials)
}

/// Delete a session by token. Idempotent — returns `Ok(())` even if the
/// session did not exist.
pub async fn delete(write_actor: &WriteActorHandle, token: &str) -> Result<(), ModelError> {
    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::GenericDelete {
            table: TableName::Sessions,
            filter_columns: vec!["token"],
            filter_values: vec![SqlValue::text(token)],
            reply: tx,
        })
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    rx.await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}

/// Delete all expired sessions. Returns the number of rows removed.
pub async fn delete_expired(write_actor: &WriteActorHandle) -> Result<u64, ModelError> {
    let (tx, rx) = oneshot::channel();
    write_actor
        .send_low(WriteCommand::DeleteExpiredSessions { reply: tx })
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    rx.await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Delete all sessions for a given user (e.g. on password change or account
/// deletion). Returns the number of rows removed.
pub async fn delete_by_user(
    write_actor: &WriteActorHandle,
    user_id: UserId,
) -> Result<u64, ModelError> {
    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::GenericDelete {
            table: TableName::Sessions,
            filter_columns: vec!["user_id"],
            filter_values: vec![SqlValue::text(user_id.to_string())],
            reply: tx,
        })
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    rx.await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

// ---------------------------------------------------------------------------
// Internal row type for sqlx::query_as.
// ---------------------------------------------------------------------------

#[derive(Debug, sqlx::FromRow)]
struct SessionRow {
    token: String,
    user_id: UserId,
    created_at: i64,
    expires_at: i64,
    pin_override_expires_at: Option<i64>,
}

impl From<SessionRow> for Session {
    fn from(r: SessionRow) -> Self {
        Session {
            token: r.token,
            user_id: r.user_id,
            created_at: r.created_at,
            expires_at: r.expires_at,
            pin_override_expires_at: r.pin_override_expires_at,
        }
    }
}
