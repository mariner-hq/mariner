use super::model::{NewUser, User};
use crate::domain::UserId;
use crate::models::error::ModelError;
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WriteCommand};
use sqlx::SqlitePool;
use tokio::sync::oneshot;

// ---------------------------------------------------------------------------
// User repository functions
// ---------------------------------------------------------------------------

/// Insert a new user and return the full row with its generated id.
///
/// MAR-034: new accounts start unrestricted — the parental-control columns
/// are not part of the insert and default to NULL.
pub async fn insert(write_actor: &WriteActorHandle, new: &NewUser) -> Result<User, ModelError> {
    let is_admin_int: i64 = if new.is_admin { 1 } else { 0 };
    let id = UserId::new();

    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::GenericInsert {
            table: TableName::Users,
            columns: vec![
                "id",
                "username",
                "password_hash",
                "display_name",
                "is_admin",
                "created_at",
                "updated_at",
            ],
            values: vec![
                SqlValue::text(id.to_string()),
                SqlValue::text(&new.username),
                SqlValue::text(&new.password_hash),
                match &new.display_name {
                    Some(d) => SqlValue::text(d),
                    None => SqlValue::null(),
                },
                SqlValue::integer(is_admin_int),
                SqlValue::integer(new.created_at),
                SqlValue::integer(new.updated_at),
            ],
            reply: tx,
        })
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    rx.await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(User {
        id,
        username: new.username.clone(),
        password_hash: new.password_hash.clone(),
        display_name: new.display_name.clone(),
        is_admin: new.is_admin,
        max_content_rating: None,
        pin_hash: None,
        pin_failed_attempts: 0,
        pin_locked_until: None,
        created_at: new.created_at,
        updated_at: new.updated_at,
    })
}

/// Find a user by username.
pub async fn find_by_username(pool: &SqlitePool, username: &str) -> Result<User, ModelError> {
    sqlx::query_as::<_, User>(
        "SELECT id, username, password_hash, display_name, is_admin, \
                    max_content_rating, pin_hash, pin_failed_attempts, pin_locked_until, \
                    created_at, updated_at \
             FROM users WHERE username = ?1",
    )
    .bind(username)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?
    .ok_or_else(|| ModelError::UserNotFound(username.to_owned()))
}

/// Find a user by their id.
pub async fn find_by_id(pool: &SqlitePool, id: UserId) -> Result<User, ModelError> {
    sqlx::query_as::<_, User>(
        "SELECT id, username, password_hash, display_name, is_admin, \
                    max_content_rating, pin_hash, pin_failed_attempts, pin_locked_until, \
                    created_at, updated_at \
             FROM users WHERE id = ?1",
    )
    .bind(id.clone())
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?
    .ok_or_else(|| ModelError::UserNotFound(id.to_string()))
}

/// Fields for updating an existing user.
///
/// MAR-034: `max_content_rating`/`pin_hash` follow the same full-replace
/// convention as `display_name` — `Some(value)` sets the column, `None`
/// clears it to NULL. The service hashes the plaintext PIN before building
/// `pin_hash`; it never appears in cleartext here.
#[derive(Debug, Clone)]
pub struct UpdateUser {
    pub id: UserId,
    pub display_name: Option<String>,
    pub is_admin: bool,
    /// New max content rating (`None` = clear the restriction).
    pub max_content_rating: Option<String>,
    /// New PIN hash (`None` = clear the PIN).
    pub pin_hash: Option<String>,
}

/// Update a user's mutable fields by id.
/// Returns `UserNotFound` if no user with the given id exists.
pub async fn update(
    pool: &SqlitePool,
    write_actor: &WriteActorHandle,
    params: &UpdateUser,
) -> Result<User, ModelError> {
    let is_admin_int: i64 = if params.is_admin { 1 } else { 0 };
    let now = crate::util::now_secs()?;

    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::GenericUpdate {
            table: TableName::Users,
            set_columns: vec![
                "display_name",
                "is_admin",
                "max_content_rating",
                "pin_hash",
                "updated_at",
            ],
            set_values: vec![
                match &params.display_name {
                    Some(d) => SqlValue::text(d),
                    None => SqlValue::null(),
                },
                SqlValue::integer(is_admin_int),
                match &params.max_content_rating {
                    Some(r) => SqlValue::text(r),
                    None => SqlValue::null(),
                },
                match &params.pin_hash {
                    Some(h) => SqlValue::text(h),
                    None => SqlValue::null(),
                },
                SqlValue::integer(now),
            ],
            filter_columns: vec!["id"],
            filter_values: vec![SqlValue::text(params.id.to_string())],
            reply: tx,
        })
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    let rows = rx
        .await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    if rows == 0 {
        return Err(ModelError::UserNotFound(params.id.to_string()));
    }

    // Read back the updated row to get accurate timestamps and server-set fields.
    // The actor returns rows_affected, not the row itself.
    find_by_id(pool, params.id.clone()).await
}

/// Count the total number of users. Used by the first-run registration check
/// (MAR-032): when count is zero, the first admin can be created without auth.
pub async fn count(pool: &SqlitePool) -> Result<i64, ModelError> {
    let row: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM users")
        .fetch_one(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.0)
}

/// Return every user, ordered by username.
pub async fn find_all(pool: &SqlitePool) -> Result<Vec<User>, ModelError> {
    sqlx::query_as::<_, User>(
        "SELECT id, username, password_hash, display_name, is_admin, \
                    max_content_rating, pin_hash, pin_failed_attempts, pin_locked_until, \
                    created_at, updated_at \
         FROM users ORDER BY username",
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Delete a user by id.
/// Idempotent — returns `Ok(())` even if the user does not exist.
pub async fn delete(write_actor: &WriteActorHandle, id: UserId) -> Result<(), ModelError> {
    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::GenericDelete {
            table: TableName::Users,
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

// ---------------------------------------------------------------------------
// OIDC identity linking
// ---------------------------------------------------------------------------

/// Find a user by their OIDC (issuer, subject) identity.
pub async fn find_by_oidc(
    pool: &SqlitePool,
    issuer: &str,
    subject: &str,
) -> Result<User, ModelError> {
    sqlx::query_as::<_, User>(
        "SELECT id, username, password_hash, display_name, is_admin, \
                    max_content_rating, pin_hash, pin_failed_attempts, pin_locked_until, \
                    created_at, updated_at \
         FROM users WHERE oidc_issuer = ?1 AND oidc_subject = ?2",
    )
    .bind(issuer)
    .bind(subject)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?
    .ok_or_else(|| ModelError::UserNotFound(format!("oidc:{issuer}:{subject}")))
}

/// Link an existing user to an OIDC identity.
pub async fn link_oidc(
    write_actor: &WriteActorHandle,
    user_id: UserId,
    issuer: &str,
    subject: &str,
) -> Result<(), ModelError> {
    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::GenericUpdate {
            table: TableName::Users,
            set_columns: vec!["oidc_issuer", "oidc_subject"],
            set_values: vec![SqlValue::text(issuer), SqlValue::text(subject)],
            filter_columns: vec!["id"],
            filter_values: vec![SqlValue::text(user_id.to_string())],
            reply: tx,
        })
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    rx.await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}

// ---------------------------------------------------------------------------
// PIN override failure state (MAR-034 production hardening)
// ---------------------------------------------------------------------------

/// Increment the consecutive-failed-PIN-attempts counter and return the new
/// count. The caller decides whether the new count crosses the lockout
/// threshold and calls [`set_pin_locked`] accordingly.
///
/// Reads the current value, increments it, then writes back. The WriteActor
/// serializes all writes, so there is no race window.
pub async fn record_pin_failure(
    pool: &SqlitePool,
    write_actor: &WriteActorHandle,
    user_id: UserId,
) -> Result<i64, ModelError> {
    let user = find_by_id(pool, user_id.clone()).await?;
    let new_count = user.pin_failed_attempts + 1;

    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::GenericUpdate {
            table: TableName::Users,
            set_columns: vec!["pin_failed_attempts"],
            set_values: vec![SqlValue::integer(new_count)],
            filter_columns: vec!["id"],
            filter_values: vec![SqlValue::text(user_id.to_string())],
            reply: tx,
        })
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    rx.await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(new_count)
}

/// Lock the PIN override until `locked_until` (unix seconds), resetting the
/// attempt counter. A `None` value unlocks.
pub async fn set_pin_locked(
    write_actor: &WriteActorHandle,
    user_id: UserId,
    locked_until: Option<i64>,
) -> Result<(), ModelError> {
    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::GenericUpdate {
            table: TableName::Users,
            set_columns: vec!["pin_locked_until", "pin_failed_attempts"],
            set_values: vec![
                match locked_until {
                    Some(v) => SqlValue::integer(v),
                    None => SqlValue::null(),
                },
                SqlValue::integer(0),
            ],
            filter_columns: vec!["id"],
            filter_values: vec![SqlValue::text(user_id.to_string())],
            reply: tx,
        })
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    rx.await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}

/// Reset the failure counter and clear any active lock (successful PIN entry
/// or an expired lock).
pub async fn clear_pin_failures(
    write_actor: &WriteActorHandle,
    user_id: UserId,
) -> Result<(), ModelError> {
    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::GenericUpdate {
            table: TableName::Users,
            set_columns: vec!["pin_failed_attempts", "pin_locked_until"],
            set_values: vec![SqlValue::integer(0), SqlValue::null()],
            filter_columns: vec!["id"],
            filter_values: vec![SqlValue::text(user_id.to_string())],
            reply: tx,
        })
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    rx.await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}
