use super::model::{NewUser, User};
use crate::domain::UserId;
use crate::models::error::ModelError;
use sqlx::SqlitePool;

// ---------------------------------------------------------------------------
// User repository functions
// ---------------------------------------------------------------------------

/// Insert a new user and return the full row with its generated id.
pub async fn insert(pool: &SqlitePool, new: &NewUser) -> Result<User, ModelError> {
    let is_admin_int: i64 = if new.is_admin { 1 } else { 0 };

    sqlx::query_as::<_, User>(
            "INSERT INTO users (username, password_hash, display_name, is_admin, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6) \
             RETURNING id, username, password_hash, display_name, is_admin, created_at, updated_at",
        )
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
        "SELECT id, username, password_hash, display_name, is_admin, created_at, updated_at \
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
        "SELECT id, username, password_hash, display_name, is_admin, created_at, updated_at \
             FROM users WHERE id = ?1",
    )
    .bind(id)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?
    .ok_or_else(|| ModelError::UserNotFound(id.to_string()))
}

/// Fields for updating an existing user.
#[derive(Debug, Clone)]
pub struct UpdateUser {
    pub id: UserId,
    pub display_name: Option<String>,
    pub is_admin: bool,
}

/// Update a user's display_name and is_admin flag by id.
/// Returns `UserNotFound` if no user with the given id exists.
pub async fn update(pool: &SqlitePool, params: &UpdateUser) -> Result<User, ModelError> {
    let is_admin_int: i64 = if params.is_admin { 1 } else { 0 };
    let now = crate::util::now_secs()?;

    let rows = sqlx::query(
        "UPDATE users SET display_name = ?1, is_admin = ?2, updated_at = ?3 WHERE id = ?4",
    )
    .bind(&params.display_name)
    .bind(is_admin_int)
    .bind(now)
    .bind(params.id)
    .execute(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?
    .rows_affected();

    if rows == 0 {
        return Err(ModelError::UserNotFound(params.id.to_string()));
    }

    find_by_id(pool, params.id).await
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

/// Return every user, ordered by id.
pub async fn find_all(pool: &SqlitePool) -> Result<Vec<User>, ModelError> {
    sqlx::query_as::<_, User>(
        "SELECT id, username, password_hash, display_name, is_admin, created_at, updated_at \
         FROM users ORDER BY id",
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
        "SELECT id, username, password_hash, display_name, is_admin, created_at, updated_at \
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
