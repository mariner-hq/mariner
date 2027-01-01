//! Session repository — typed database access for the sessions table.

use super::model::{NewSession, Session, SessionWithUser};
use crate::models::error::ModelError;
use crate::token::TokenHash;
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WriteCommand, WritePriority};
use crate::{DeviceId, ProfileId, SessionId, UserId};
use sqlx::SqlitePool;
use tokio::sync::oneshot;

/// Only hashes cross the writer queue. A queued grant can expire before execution.
#[derive(Debug)]
pub struct DeviceGrant {
    pub approver: SessionId,
    pub user_id: UserId,
    pub deadline: std::time::Instant,
    pub session_hash: TokenHash,
    pub device_hash: TokenHash,
    pub lifetime_seconds: i64,
}

pub async fn redeem_device(
    writer: &WriteActorHandle,
    grant: DeviceGrant,
) -> Result<bool, ModelError> {
    let (reply, result) = oneshot::channel();
    writer
        .send_high(WriteCommand::RedeemDevice { grant, reply })
        .await?;
    let rows = result
        .await
        .map_err(|_| ModelError::WriteUnavailable("write actor stopped".into()))??;
    Ok(rows == 1)
}

/// Insert a session; the token must be unique. New sessions never carry a PIN
/// override — only [`activate_pin_override`] sets it.
pub async fn insert(
    write_actor: &WriteActorHandle,
    new: &NewSession,
) -> Result<Session, ModelError> {
    let token_hash = TokenHash::from_raw(&new.token);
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
                SqlValue::text(token_hash.as_str()),
                SqlValue::text(new.user_id.to_string()),
                SqlValue::integer(new.created_at),
                SqlValue::integer(new.created_at),
                SqlValue::integer(new.expires_at),
            ],
            reply: tx,
        })
        .await
        .map_err(ModelError::from)?;
    rx.await
        .map_err(|_| ModelError::WriteUnavailable("write actor stopped".to_string()))?
        .map_err(ModelError::from)?;

    Ok(Session {
        id: new.id.clone(),
        user_id: new.user_id.clone(),
        device_id: None,
        last_seen_at: new.created_at,
        created_at: new.created_at,
        expires_at: new.expires_at,
        pin_override_expires_at: None,
    })
}

/// The session for a token, excluding expired ones — callers treat unknown and
/// expired alike.
pub async fn find_by_token(pool: &SqlitePool, token: &str) -> Result<Option<Session>, ModelError> {
    let token_hash = TokenHash::from_raw(token);
    sqlx::query_as!(
        SessionRow,
        "SELECT id AS \"id!: SessionId\", \
                user_id AS \"user_id!: UserId\", \
                device_id AS \"device_id?: DeviceId\", \
                last_seen_at AS \"last_seen_at!: i64\", \
                created_at AS \"created_at!: i64\", \
                expires_at AS \"expires_at!: i64\", \
                pin_override_expires_at AS \"pin_override_expires_at?: i64\" \
         FROM sessions WHERE token = ?1 AND expires_at > unixepoch()",
        token_hash.as_str()
    )
    .fetch_optional(pool)
    .await
    .map_err(ModelError::from)
    .map(|opt| opt.map(|r| r.into()))
}

/// Every session with its user's name, newest first.
///
/// Expired rows are included so the admin list can badge them; callers compare
/// the opaque session id for `is_current`.
pub async fn list_all(
    pool: &SqlitePool,
    page: mariner_types::PageWindow,
) -> Result<Vec<SessionWithUser>, ModelError> {
    let limit = page.fetch_limit();
    let offset = page.offset();
    sqlx::query_as!(
        SessionWithUser,
        "SELECT s.id AS \"id!: SessionId\", \
                s.user_id AS \"user_id!: UserId\", \
                u.username AS \"username!: String\", \
                u.display_name AS \"display_name?: String\", \
                s.device_id AS \"device_id?: DeviceId\", \
                d.label AS \"device_label?: String\", \
                d.name AS \"device_name?: String\", \
                d.platform AS \"device_platform?: String\", \
                d.browser AS \"device_browser?: String\", \
                s.last_seen_at AS \"last_seen_at!: i64\", \
                s.created_at AS \"created_at!: i64\", \
                s.expires_at AS \"expires_at!: i64\" \
         FROM sessions s JOIN users u ON u.id = s.user_id \
         LEFT JOIN devices d ON d.id = s.device_id \
         ORDER BY s.created_at DESC, s.id DESC LIMIT ?1 OFFSET ?2",
        limit,
        offset
    )
    .fetch_all(pool)
    .await
    .map_err(ModelError::from)
}

/// One user's sessions, newest first; expired rows included so the owner's
/// device list can badge them.
pub async fn list_for_user(
    pool: &SqlitePool,
    user_id: UserId,
    page: mariner_types::PageWindow,
) -> Result<Vec<SessionWithUser>, ModelError> {
    let limit = page.fetch_limit();
    let offset = page.offset();
    sqlx::query_as!(
        SessionWithUser,
        "SELECT s.id AS \"id!: SessionId\", \
                s.user_id AS \"user_id!: UserId\", \
                u.username AS \"username!: String\", \
                u.display_name AS \"display_name?: String\", \
                s.device_id AS \"device_id?: DeviceId\", \
                d.label AS \"device_label?: String\", \
                d.name AS \"device_name?: String\", \
                d.platform AS \"device_platform?: String\", \
                d.browser AS \"device_browser?: String\", \
                s.last_seen_at AS \"last_seen_at!: i64\", \
                s.created_at AS \"created_at!: i64\", \
                s.expires_at AS \"expires_at!: i64\" \
         FROM sessions s JOIN users u ON u.id = s.user_id \
         LEFT JOIN devices d ON d.id = s.device_id \
         WHERE s.user_id = ?1 \
         ORDER BY s.created_at DESC, s.id DESC LIMIT ?2 OFFSET ?3",
        user_id,
        limit,
        offset
    )
    .fetch_all(pool)
    .await
    .map_err(ModelError::from)
}

/// One timestamp per account, independent of the current session page.
pub async fn last_active_by_user(
    pool: &SqlitePool,
) -> Result<std::collections::HashMap<UserId, i64>, ModelError> {
    let rows = sqlx::query!(
        "SELECT user_id AS \"user_id!: UserId\", MAX(last_seen_at) AS \"seen!: i64\" FROM sessions GROUP BY user_id"
    ).fetch_all(pool).await?;
    Ok(rows
        .into_iter()
        .map(|row| (row.user_id, row.seen))
        .collect())
}

/// The session with this opaque id — the admin revoke path.
pub async fn find_by_id(pool: &SqlitePool, id: SessionId) -> Result<Option<Session>, ModelError> {
    sqlx::query_as!(
        SessionRow,
        "SELECT id AS \"id!: SessionId\", \
                user_id AS \"user_id!: UserId\", \
                device_id AS \"device_id?: DeviceId\", \
                last_seen_at AS \"last_seen_at!: i64\", \
                created_at AS \"created_at!: i64\", \
                expires_at AS \"expires_at!: i64\", \
                pin_override_expires_at AS \"pin_override_expires_at?: i64\" \
         FROM sessions WHERE id = ?1",
        id
    )
    .fetch_optional(pool)
    .await
    .map_err(ModelError::from)
    .map(|opt| opt.map(Into::into))
}

/// The validated session joined with its user and profile — the single-lookup
/// hot path for every authenticated request. `password_hash` and PIN state are
/// deliberately excluded.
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
    pub profile_theme_id: Option<String>,
    pub max_content_rating: Option<String>,
    pub profile_created_at: i64,
    pub profile_updated_at: i64,
    pub pin_override_active: bool,
    pub device_id: Option<DeviceId>,
    pub last_seen_at: i64,
}

/// The user and profile for a bearer token, excluding expired sessions;
/// `Ok(None)` means invalid credentials.
pub async fn find_valid_with_user(
    pool: &SqlitePool,
    token: &str,
) -> Result<Option<ValidatedSessionRow>, ModelError> {
    find_valid_by_hash(pool, &TokenHash::from_raw(token)).await
}

/// Recheck delegated requests without retaining the parent session secret.
pub async fn find_valid_by_hash(
    pool: &SqlitePool,
    token_hash: &TokenHash,
) -> Result<Option<ValidatedSessionRow>, ModelError> {
    sqlx::query_as!(
        ValidatedSessionRow,
        "SELECT u.id AS \"id!: UserId\", \
                s.id AS \"session_id!: SessionId\", \
                u.username AS \"username!: String\", \
                u.display_name AS \"display_name?: String\", \
                u.is_admin AS \"is_admin!: bool\", \
                u.created_at AS \"created_at!: i64\", \
                u.updated_at AS \"updated_at!: i64\", \
                p.id AS \"profile_id!: ProfileId\", \
                p.display_name AS \"profile_display_name!: String\", \
                p.kind AS \"profile_kind!: String\", \
                p.avatar_key AS \"profile_avatar_key?: String\", \
                p.theme_id AS \"profile_theme_id?: String\", \
                p.max_content_rating AS \"max_content_rating?: String\", \
                p.created_at AS \"profile_created_at!: i64\", \
                p.updated_at AS \"profile_updated_at!: i64\", \
                CASE WHEN s.pin_override_expires_at IS NOT NULL \
                      AND s.pin_override_expires_at > unixepoch() \
                     THEN 1 ELSE 0 END AS \"pin_override_active!: bool\", \
                s.device_id AS \"device_id?: DeviceId\", \
                s.last_seen_at AS \"last_seen_at!: i64\" \
         FROM sessions s JOIN users u ON s.user_id = u.id \
         JOIN profiles p ON p.user_id = u.id \
         WHERE s.token = ?1 AND s.expires_at > unixepoch()",
        token_hash.as_str()
    )
    .fetch_optional(pool)
    .await
    .map_err(ModelError::from)
}

/// Delete a session by id. Idempotent.
pub async fn delete_by_id(write_actor: &WriteActorHandle, id: SessionId) -> Result<(), ModelError> {
    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::GenericDelete {
            table: TableName::Sessions,
            filter_columns: vec!["id"],
            filter_values: vec![SqlValue::text(id.to_string())],
            reply: tx,
        })
        .await
        .map_err(ModelError::from)?;
    rx.await
        .map_err(|_| ModelError::WriteUnavailable("write actor stopped".to_string()))?
        .map_err(ModelError::from)?;
    Ok(())
}

pub async fn count_active(pool: &SqlitePool) -> Result<i64, ModelError> {
    let count = sqlx::query_scalar!(
        "SELECT COUNT(*) AS \"count!: i64\" FROM sessions WHERE expires_at > unixepoch()"
    )
    .fetch_one(pool)
    .await
    .map_err(ModelError::from)?;
    Ok(count)
}

/// Check only the parents of outstanding download grants. Bound each dynamic
/// IN list below SQLite's compatibility limit, even with a full registry.
pub async fn active_subset(
    pool: &SqlitePool,
    ids: &std::collections::HashSet<SessionId>,
) -> Result<std::collections::HashSet<SessionId>, ModelError> {
    let mut active = std::collections::HashSet::new();
    for batch in ids.iter().collect::<Vec<_>>().chunks(500) {
        let mut query = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
            "SELECT id FROM sessions WHERE expires_at > unixepoch() AND id IN (",
        );
        let mut list = query.separated(", ");
        for id in batch {
            list.push_bind(id.as_str());
        }
        query.push(")");
        active.extend(
            query
                .build_query_scalar::<SessionId>()
                .fetch_all(pool)
                .await
                .map_err(ModelError::from)?,
        );
    }
    Ok(active)
}

/// Set `pin_override_expires_at` to the session's own `expires_at`, so the
/// override lasts the remainder of the session and dies with it. Returns
/// `InvalidCredentials` when the session is missing or already expired.
pub async fn activate_pin_override(
    pool: &SqlitePool,
    write_actor: &WriteActorHandle,
    token: &str,
) -> Result<i64, ModelError> {
    let token_hash = TokenHash::from_raw(token);
    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::ActivatePinOverride {
            token: token_hash.as_str().to_owned(),
            reply: tx,
        })
        .await
        .map_err(ModelError::from)?;
    let rows = rx
        .await
        .map_err(|_| ModelError::WriteUnavailable("write actor stopped".to_string()))?
        .map_err(ModelError::from)?;

    if rows == 0 {
        return Err(ModelError::InvalidCredentials);
    }

    // Read back the row — the actor returns rows affected, not the new value.
    let session = find_by_token(pool, token)
        .await?
        .ok_or(ModelError::InvalidCredentials)?;
    session
        .pin_override_expires_at
        .ok_or(ModelError::InvalidCredentials)
}

/// Delete a session by token. Idempotent.
pub async fn delete(write_actor: &WriteActorHandle, token: &str) -> Result<(), ModelError> {
    let token_hash = TokenHash::from_raw(token);
    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::GenericDelete {
            table: TableName::Sessions,
            filter_columns: vec!["token"],
            filter_values: vec![SqlValue::text(token_hash.as_str())],
            reply: tx,
        })
        .await
        .map_err(ModelError::from)?;
    rx.await
        .map_err(|_| ModelError::WriteUnavailable("write actor stopped".to_string()))?
        .map_err(ModelError::from)?;
    Ok(())
}

/// Delete all expired sessions; returns rows removed.
pub async fn delete_expired(write_actor: &WriteActorHandle) -> Result<u64, ModelError> {
    let (tx, rx) = oneshot::channel();
    write_actor
        .send_low(WriteCommand::DeleteExpiredSessions { reply: tx })
        .await
        .map_err(ModelError::from)?;
    rx.await
        .map_err(|_| ModelError::WriteUnavailable("write actor stopped".to_string()))?
        .map_err(ModelError::from)
}

/// Revoke every session except the one bearing `keep_token`, so the caller's own
/// device survives a mass sign-out.
pub async fn delete_all_except(
    write_actor: &WriteActorHandle,
    keep_token: &str,
) -> Result<u64, ModelError> {
    let keep_hash = TokenHash::from_raw(keep_token);
    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::DeleteAllSessionsExcept {
            keep_token: keep_hash.as_str().to_owned(),
            reply: tx,
        })
        .await
        .map_err(ModelError::from)?;
    rx.await
        .map_err(|_| ModelError::WriteUnavailable("write actor stopped".to_string()))?
        .map_err(ModelError::from)
}

/// Revoke one user's sessions except the one bearing `keep_token`, so a
/// self-service password change never touches anyone else.
pub async fn delete_for_user_except(
    write_actor: &WriteActorHandle,
    user_id: UserId,
    keep_token: &str,
) -> Result<u64, ModelError> {
    let keep_hash = TokenHash::from_raw(keep_token);
    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::DeleteUserSessionsExcept {
            user_id,
            keep_token: keep_hash.as_str().to_owned(),
            reply: tx,
        })
        .await
        .map_err(ModelError::from)?;
    rx.await
        .map_err(|_| ModelError::WriteUnavailable("write actor stopped".to_string()))?
        .map_err(ModelError::from)
}

/// Delete all sessions for a user; returns rows removed.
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
        .await
        .map_err(ModelError::from)?;
    rx.await
        .map_err(|_| ModelError::WriteUnavailable("write actor stopped".to_string()))?
        .map_err(ModelError::from)
}

/// Link a session to its device — set once, right after insert.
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
        .map_err(ModelError::from)?;
    Ok(())
}

/// Bump `last_seen_at`. The middleware only calls this when the stored value is
/// stale, so the write lane stays quiet.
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
        .map_err(ModelError::from)?;
    Ok(())
}

#[derive(Debug, sqlx::FromRow)]
struct SessionRow {
    id: SessionId,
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
            user_id: r.user_id,
            device_id: r.device_id,
            last_seen_at: r.last_seen_at,
            created_at: r.created_at,
            expires_at: r.expires_at,
            pin_override_expires_at: r.pin_override_expires_at,
        }
    }
}
