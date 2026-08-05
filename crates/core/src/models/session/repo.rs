//! Session repository — typed database access for the sessions table (MAR-032).

use super::model::{NewSession, Session};
use crate::domain::UserId;
use crate::models::error::ModelError;
use sqlx::SqlitePool;

/// Insert a new session. The token must be unique (PRIMARY KEY in the table).
/// New sessions never carry a PIN override (MAR-034) — the column defaults
/// to NULL and is only set by [`activate_pin_override`].
pub async fn insert(pool: &SqlitePool, new: &NewSession) -> Result<Session, ModelError> {
    sqlx::query_as::<_, SessionRow>(
        "INSERT INTO sessions (token, user_id, created_at, expires_at) \
         VALUES (?1, ?2, ?3, ?4) \
         RETURNING token, user_id, created_at, expires_at, pin_override_expires_at",
    )
    .bind(&new.token)
    .bind(new.user_id.clone())
    .bind(new.created_at)
    .bind(new.expires_at)
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
    .map(|r| r.into())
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
pub async fn activate_pin_override(pool: &SqlitePool, token: &str) -> Result<i64, ModelError> {
    let row: Option<(i64,)> = sqlx::query_as(
        "UPDATE sessions \
            SET pin_override_expires_at = expires_at \
          WHERE token = ?1 AND expires_at > unixepoch() \
          RETURNING pin_override_expires_at",
    )
    .bind(token)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    row.map(|(expires_at,)| expires_at)
        .ok_or(ModelError::InvalidCredentials)
}

/// Delete a session by token. Idempotent — returns `Ok(())` even if the
/// session did not exist.
pub async fn delete(pool: &SqlitePool, token: &str) -> Result<(), ModelError> {
    sqlx::query("DELETE FROM sessions WHERE token = ?1")
        .bind(token)
        .execute(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}

/// Delete all expired sessions. Returns the number of rows removed.
pub async fn delete_expired(pool: &SqlitePool) -> Result<u64, ModelError> {
    sqlx::query("DELETE FROM sessions WHERE expires_at <= unixepoch()")
        .execute(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
        .map(|r| r.rows_affected())
}

/// Delete all sessions for a given user (e.g. on password change or account
/// deletion). Returns the number of rows removed.
pub async fn delete_by_user(pool: &SqlitePool, user_id: UserId) -> Result<u64, ModelError> {
    sqlx::query("DELETE FROM sessions WHERE user_id = ?1")
        .bind(user_id)
        .execute(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
        .map(|r| r.rows_affected())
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
