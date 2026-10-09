//! Session repository — typed database access for the sessions table.

use super::model::{NewSession, Session, SessionWithUser};
use crate::models::error::ModelError;
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WriteCommand, WritePriority};
use crate::{DeviceId, ProfileId, SessionId, UserId};
use sqlx::SqlitePool;
use tokio::sync::oneshot;

/// Insert a new session. The token must be unique (UNIQUE in the table).
/// New sessions never carry a PIN override — the column defaults
/// to NULL and is only set by [`activate_pin_override`].
pub async fn insert(
    write_actor: &WriteActorHandle,
    new: &NewSession,
) -> Result<Session, ModelError> {
    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::GenericInsert {
            table: TableName::Sessions,
            columns: vec![
                "id",
                "token",
                "user_id",
                "last_seen_at",
                "created_at",
                "expires_at",
            ],
            values: vec![
                SqlValue::text(new.id.to_string()),
                SqlValue::text(&new.token),
                SqlValue::text(new.user_id.to_string()),
                SqlValue::integer(new.created_at),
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
        id: new.id.clone(),
        token: new.token.clone(),
        user_id: new.user_id.clone(),
        device_id: None,
        last_seen_at: new.created_at,
        created_at: new.created_at,
        expires_at: new.expires_at,
        pin_override_expires_at: None,
    })
}

/// Find a session by its token. Returns `Ok(None)` if the session does not
/// exist or has expired — callers should treat both cases the same way.
pub async fn find_by_token(pool: &SqlitePool, token: &str) -> Result<Option<Session>, ModelError> {
    sqlx::query_as::<_, SessionRow>(
        "SELECT id, token, user_id, device_id, last_seen_at, created_at, expires_at, \
                pin_override_expires_at \
         FROM sessions WHERE token = ?1 AND expires_at > unixepoch()",
    )
    .bind(token)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
    .map(|opt| opt.map(|r| r.into()))
}

/// Every session row with its owning user's name, newest first.
///
/// Admin device list: expired rows are included so the UI can badge them
/// (revoking an expired row is an idempotent no-op). The raw token is
/// selected for the `is_current` cookie comparison but never serialized.
pub async fn list_all(pool: &SqlitePool) -> Result<Vec<SessionWithUser>, ModelError> {
    sqlx::query_as::<_, SessionWithUser>(
        "SELECT s.id, s.token, s.user_id, u.username, u.display_name, \
                s.device_id, d.label AS device_label, d.name AS device_name, \
                d.platform AS device_platform, d.browser AS device_browser, \
                s.last_seen_at, s.created_at, s.expires_at \
         FROM sessions s JOIN users u ON u.id = s.user_id \
         LEFT JOIN devices d ON d.id = s.device_id \
         ORDER BY s.created_at DESC",
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Every session belonging to one user, newest first. Expired rows are
/// included so the owner's device list can badge them.
pub async fn list_for_user(
    pool: &SqlitePool,
    user_id: UserId,
) -> Result<Vec<SessionWithUser>, ModelError> {
    sqlx::query_as::<_, SessionWithUser>(
        "SELECT s.id, s.token, s.user_id, u.username, u.display_name, \
                s.device_id, d.label AS device_label, d.name AS device_name, \
                d.platform AS device_platform, d.browser AS device_browser, \
                s.last_seen_at, s.created_at, s.expires_at \
         FROM sessions s JOIN users u ON u.id = s.user_id \
         LEFT JOIN devices d ON d.id = s.device_id \
         WHERE s.user_id = ?1 \
         ORDER BY s.created_at DESC",
    )
    .bind(user_id)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find a session by its opaque id (the admin revoke path).
pub async fn find_by_id(pool: &SqlitePool, id: SessionId) -> Result<Option<Session>, ModelError> {
    sqlx::query_as::<_, SessionRow>(
        "SELECT id, token, user_id, device_id, last_seen_at, created_at, expires_at, \
                pin_override_expires_at \
         FROM sessions WHERE id = ?1",
    )
    .bind(id)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
    .map(|opt| opt.map(Into::into))
}

/// A validated session JOINed with the user row and profile the middleware
/// needs — the single-lookup hot path for every authenticated request.
/// `password_hash` and PIN state are deliberately excluded (see
/// `AuthService::validate_session`).
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct ValidatedSessionRow {
    pub id: UserId,
    pub session_id: SessionId,
    pub username: String,
    pub display_name: Option<String>,
    pub is_admin: bool,
    pub created_at: i64,
    pub updated_at: i64,
    pub profile_id: ProfileId,
    pub profile_display_name: String,
    pub profile_kind: String,
    pub profile_avatar_key: Option<String>,
    pub max_content_rating: Option<String>,
    pub profile_created_at: i64,
    pub profile_updated_at: i64,
    pub pin_override_active: bool,
    pub device_id: Option<DeviceId>,
    pub last_seen_at: i64,
}

/// Find the session's user and profile by bearer token (single JOIN),
/// excluding expired sessions. `Ok(None)` when the token is unknown or
/// expired — callers treat both as invalid credentials.
pub async fn find_valid_with_user(
    pool: &SqlitePool,
    token: &str,
) -> Result<Option<ValidatedSessionRow>, ModelError> {
    sqlx::query_as::<_, ValidatedSessionRow>(
        "SELECT u.id, s.id AS session_id, u.username, u.display_name, u.is_admin, \
                u.created_at, u.updated_at, \
                p.id AS profile_id, p.display_name AS profile_display_name, \
                p.kind AS profile_kind, p.avatar_key AS profile_avatar_key, \
                p.max_content_rating, \
                p.created_at AS profile_created_at, p.updated_at AS profile_updated_at, \
                CASE WHEN s.pin_override_expires_at IS NOT NULL \
                      AND s.pin_override_expires_at > unixepoch() \
                     THEN 1 ELSE 0 END AS pin_override_active, \
                s.device_id, s.last_seen_at \
         FROM sessions s JOIN users u ON s.user_id = u.id \
         JOIN profiles p ON p.user_id = u.id \
         WHERE s.token = ?1 AND s.expires_at > unixepoch()",
    )
    .bind(token)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Delete a session by its opaque id. Idempotent — returns `Ok()` even if
/// the session did not exist.
pub async fn delete_by_id(write_actor: &WriteActorHandle, id: SessionId) -> Result<(), ModelError> {
    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::GenericDelete {
            table: TableName::Sessions,
            filter_columns: vec!["id"],
            filter_values: vec![SqlValue::text(id.to_string())],
            reply: tx,
        })
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    rx.await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}

/// Count non-expired sessions (across all users).
pub async fn count_active(pool: &SqlitePool) -> Result<i64, ModelError> {
    let row: (i64,) =
        sqlx::query_as("SELECT COUNT(*) FROM sessions WHERE expires_at > unixepoch()")
            .fetch_one(pool)
            .await
            .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.0)
}

/// Activate the session-scoped PIN override: `pin_override_expires_at`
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

/// Delete a session by token. Idempotent — returns `Ok()` even if the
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

/// Revoke every session except the one bearing `keep_token` (the caller's
/// own device survives a mass sign-out). Returns the number of rows removed.
pub async fn delete_all_except(
    write_actor: &WriteActorHandle,
    keep_token: &str,
) -> Result<u64, ModelError> {
    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::DeleteAllSessionsExcept {
            keep_token: keep_token.to_owned(),
            reply: tx,
        })
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    rx.await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Revoke one user's sessions except the one bearing `keep_token` — scoped to
/// that account, so a self-service password change never touches anyone else.
pub async fn delete_for_user_except(
    write_actor: &WriteActorHandle,
    user_id: UserId,
    keep_token: &str,
) -> Result<u64, ModelError> {
    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::DeleteUserSessionsExcept {
            user_id,
            keep_token: keep_token.to_owned(),
            reply: tx,
        })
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

/// Link a session to its device — set once immediately after insert.
pub async fn set_device(
    write_actor: &WriteActorHandle,
    id: &SessionId,
    device_id: &DeviceId,
) -> Result<(), ModelError> {
    write_actor
        .update(
            WritePriority::High,
            TableName::Sessions,
            vec!["device_id"],
            vec![SqlValue::text(device_id.to_string())],
            vec!["id"],
            vec![SqlValue::text(id.to_string())],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}

/// Bump a session's `last_seen_at`. The middleware calls this only when the
/// stored value is stale, so the write lane stays quiet.
pub async fn touch(
    write_actor: &WriteActorHandle,
    id: &SessionId,
    now: i64,
) -> Result<(), ModelError> {
    write_actor
        .update(
            WritePriority::Low,
            TableName::Sessions,
            vec!["last_seen_at"],
            vec![SqlValue::integer(now)],
            vec!["id"],
            vec![SqlValue::text(id.to_string())],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}

/// Every session on one device, newest first — the device detail list.
pub async fn list_for_device(
    pool: &SqlitePool,
    device_id: &DeviceId,
) -> Result<Vec<SessionWithUser>, ModelError> {
    sqlx::query_as::<_, SessionWithUser>(
        "SELECT s.id, s.token, s.user_id, u.username, u.display_name, \
                s.device_id, d.label AS device_label, d.name AS device_name, \
                d.platform AS device_platform, d.browser AS device_browser, \
                s.last_seen_at, s.created_at, s.expires_at \
         FROM sessions s JOIN users u ON u.id = s.user_id \
         LEFT JOIN devices d ON d.id = s.device_id \
         WHERE s.device_id = ?1 \
         ORDER BY s.created_at DESC",
    )
    .bind(device_id.to_string())
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

#[derive(Debug, sqlx::FromRow)]
struct SessionRow {
    id: SessionId,
    token: String,
    user_id: UserId,
    device_id: Option<DeviceId>,
    last_seen_at: i64,
    created_at: i64,
    expires_at: i64,
    pin_override_expires_at: Option<i64>,
}

impl From<SessionRow> for Session {
    fn from(r: SessionRow) -> Self {
        Session {
            id: r.id,
            token: r.token,
            user_id: r.user_id,
            device_id: r.device_id,
            last_seen_at: r.last_seen_at,
            created_at: r.created_at,
            expires_at: r.expires_at,
            pin_override_expires_at: r.pin_override_expires_at,
        }
    }
}
