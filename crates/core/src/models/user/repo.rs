use super::model::{NewUser, User};
use crate::domain::UserId;
use crate::models::error::ModelError;
use sqlx::SqlitePool;

// ---------------------------------------------------------------------------
// User repository functions
// ---------------------------------------------------------------------------

/// Insert a new user and return the full row with its generated id.
///
/// MAR-034: new accounts start unrestricted — the parental-control columns
/// are not part of the insert and default to NULL.
pub async fn insert(pool: &SqlitePool, new: &NewUser) -> Result<User, ModelError> {
    let is_admin_int: i64 = if new.is_admin { 1 } else { 0 };
    let id = UserId::new();

    sqlx::query_as::<_, User>(
            "INSERT INTO users (id, username, password_hash, display_name, is_admin, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) \
             RETURNING id, username, password_hash, display_name, is_admin, \
                       max_content_rating, pin_hash, pin_failed_attempts, pin_locked_until, \
                       created_at, updated_at",
        )
        .bind(id)
        .bind(&new.username)
        .bind(&new.password_hash)
        .bind(&new.display_name)
        .bind(is_admin_int)
        .bind(new.created_at)
        .bind(new.updated_at)
        .fetch_one(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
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
pub async fn update(pool: &SqlitePool, params: &UpdateUser) -> Result<User, ModelError> {
    let is_admin_int: i64 = if params.is_admin { 1 } else { 0 };
    let now = crate::util::now_secs()?;

    let rows = sqlx::query(
        "UPDATE users SET display_name = ?1, is_admin = ?2, max_content_rating = ?3, \
                          pin_hash = ?4, updated_at = ?5 WHERE id = ?6",
    )
    .bind(&params.display_name)
    .bind(is_admin_int)
    .bind(&params.max_content_rating)
    .bind(&params.pin_hash)
    .bind(now)
    .bind(params.id.clone())
    .execute(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?
    .rows_affected();

    if rows == 0 {
        return Err(ModelError::UserNotFound(params.id.to_string()));
    }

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
pub async fn delete(pool: &SqlitePool, id: UserId) -> Result<(), ModelError> {
    sqlx::query("DELETE FROM users WHERE id = ?1")
        .bind(id)
        .execute(pool)
        .await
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
    pool: &SqlitePool,
    user_id: UserId,
    issuer: &str,
    subject: &str,
) -> Result<(), ModelError> {
    sqlx::query("UPDATE users SET oidc_issuer = ?1, oidc_subject = ?2 WHERE id = ?3")
        .bind(issuer)
        .bind(subject)
        .bind(user_id)
        .execute(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}

// ---------------------------------------------------------------------------
// PIN override failure state (MAR-034 production hardening)
// ---------------------------------------------------------------------------

/// Increment the consecutive-failed-PIN-attempts counter and return the new
/// count. The caller decides whether the new count crosses the lockout
/// threshold and calls [`set_pin_locked`] accordingly.
pub async fn record_pin_failure(pool: &SqlitePool, user_id: UserId) -> Result<i64, ModelError> {
    let row: (i64,) = sqlx::query_as(
        "UPDATE users SET pin_failed_attempts = pin_failed_attempts + 1 \
         WHERE id = ?1 RETURNING pin_failed_attempts",
    )
    .bind(user_id.clone())
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?
    .ok_or_else(|| ModelError::UserNotFound(user_id.to_string()))?;
    Ok(row.0)
}

/// Lock the PIN override until `locked_until` (unix seconds), resetting the
/// attempt counter. A `None` value unlocks.
pub async fn set_pin_locked(
    pool: &SqlitePool,
    user_id: UserId,
    locked_until: Option<i64>,
) -> Result<(), ModelError> {
    sqlx::query("UPDATE users SET pin_locked_until = ?1, pin_failed_attempts = 0 WHERE id = ?2")
        .bind(locked_until)
        .bind(user_id)
        .execute(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}

/// Reset the failure counter and clear any active lock (successful PIN entry
/// or an expired lock).
pub async fn clear_pin_failures(pool: &SqlitePool, user_id: UserId) -> Result<(), ModelError> {
    sqlx::query("UPDATE users SET pin_failed_attempts = 0, pin_locked_until = NULL WHERE id = ?1")
        .bind(user_id)
        .execute(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}
