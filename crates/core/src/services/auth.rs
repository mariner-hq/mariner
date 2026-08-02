//! Authentication service — session lifecycle and credential verification (MAR-032).
//!
//! One business capability (ADR-027): login/logout/session management. Password
//! hashing and verification is delegated to [`super::user::UserService`].

use crate::domain::UserId;
use crate::models::error::ModelError;
use crate::models::session::{self, NewSession};
use crate::models::User;
use crate::services::ServiceError;
use crate::util;
use sqlx::SqlitePool;

/// Default session lifetime — 72 hours (3 days). Used when the caller
/// does not provide an explicit expiry.
pub const DEFAULT_SESSION_EXPIRY_SECONDS: i64 = 72 * 3600;

/// Manages authentication sessions — login, logout, middleware validation,
/// and background cleanup.
#[derive(Debug, Clone)]
pub struct AuthService {
    pool: SqlitePool,
    /// Session lifetime in seconds — configurable via `[auth] session_expiry_hours`.
    session_expiry_seconds: i64,
}

impl AuthService {
    /// Create an auth service backed by the given pool with the default
    /// session expiry (72 hours).
    pub fn new(pool: SqlitePool) -> Self {
        Self {
            pool,
            session_expiry_seconds: DEFAULT_SESSION_EXPIRY_SECONDS,
        }
    }

    /// Create an auth service with a custom session expiry duration (seconds).
    pub fn with_expiry(pool: SqlitePool, session_expiry_seconds: i64) -> Self {
        Self {
            pool,
            session_expiry_seconds: session_expiry_seconds.max(60), // floor at 1 minute
        }
    }

    /// The configured session expiry duration in seconds.
    pub fn session_expiry_seconds(&self) -> i64 {
        self.session_expiry_seconds
    }

    /// Create a new session for the given user. Returns the session token
    /// (a UUID v4 string) that should be set as a cookie or returned to the
    /// client. The caller is responsible for verifying credentials first —
    /// this function assumes the user is already authenticated.
    pub async fn create_session(&self, user_id: UserId) -> Result<String, ServiceError> {
        let now = util::now_secs()?;
        let token = uuid::Uuid::new_v4().to_string();

        session::insert(
            &self.pool,
            &NewSession {
                token: token.clone(),
                user_id,
                created_at: now,
                expires_at: now + self.session_expiry_seconds,
            },
        )
        .await?;

        Ok(token)
    }

    /// Validate a session token and return the authenticated user.
    /// Returns an error if the token is missing, expired, or belongs to a
    /// user that no longer exists.
    ///
    /// Uses a single JOIN query rather than two separate lookups.
    pub async fn validate_session(&self, token: &str) -> Result<User, ServiceError> {
        let row = sqlx::query_as::<_, User>(
            "SELECT u.id, u.username, u.password_hash, u.display_name, u.is_admin, \
             u.created_at, u.updated_at \
             FROM sessions s JOIN users u ON s.user_id = u.id \
             WHERE s.token = ?1 AND s.expires_at > unixepoch()",
        )
        .bind(token)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| ServiceError::Repository(ModelError::DatabaseError(e.to_string())))?
        .ok_or(ServiceError::Repository(ModelError::InvalidCredentials))?;

        Ok(row)
    }

    /// Destroy a session (logout). Idempotent — returns `Ok(())` even if
    /// the token was already removed.
    pub async fn destroy_session(&self, token: &str) -> Result<(), ServiceError> {
        Ok(session::delete(&self.pool, token).await?)
    }

    /// Destroy all sessions for a user (e.g. on password change or account
    /// deletion).
    pub async fn destroy_user_sessions(&self, user_id: UserId) -> Result<u64, ServiceError> {
        Ok(session::delete_by_user(&self.pool, user_id).await?)
    }

    /// Delete all expired sessions. Returns the number removed. Called
    /// periodically by the background cleanup task.
    pub async fn cleanup_expired(&self) -> Result<u64, ServiceError> {
        Ok(session::delete_expired(&self.pool).await?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::user::UserService;
    use crate::test_support;

    #[tokio::test]
    async fn create_and_validate_session_round_trips() {
        let pool = test_support::test_pool().await;
        let user_svc = UserService::new(pool.clone());
        let auth = AuthService::new(pool);

        let user = user_svc
            .register_first_admin("admin", "hunter22", None)
            .await
            .expect("register admin");

        let token = auth.create_session(user.id).await.expect("create session");

        let validated = auth
            .validate_session(&token)
            .await
            .expect("validate session");
        assert_eq!(validated.id, user.id);
    }

    #[tokio::test]
    async fn validate_nonexistent_token_returns_error() {
        let pool = test_support::test_pool().await;
        let auth = AuthService::new(pool);

        let err = auth
            .validate_session("not-a-real-token")
            .await
            .expect_err("should fail");
        assert!(
            matches!(
                err,
                ServiceError::Repository(ModelError::InvalidCredentials)
            ),
            "expected InvalidCredentials, got {err:?}"
        );
    }

    #[tokio::test]
    async fn destroy_session_then_validate_fails() {
        let pool = test_support::test_pool().await;
        let user_svc = UserService::new(pool.clone());
        let auth = AuthService::new(pool);

        let user = user_svc
            .register_first_admin("admin2", "hunter22", None)
            .await
            .expect("register admin");

        let token = auth.create_session(user.id).await.expect("create session");

        auth.destroy_session(&token).await.expect("destroy session");

        let err = auth
            .validate_session(&token)
            .await
            .expect_err("should fail after logout");
        assert!(matches!(
            err,
            ServiceError::Repository(ModelError::InvalidCredentials)
        ));
    }

    #[tokio::test]
    async fn cleanup_expired_removes_old_sessions() {
        let pool = test_support::test_pool().await;
        let user_svc = UserService::new(pool.clone());
        let auth = AuthService::new(pool.clone());
        let t = test_support::now_secs();

        let user = user_svc
            .register_first_admin("admin3", "hunter22", None)
            .await
            .expect("register");

        // Manually insert an expired session (not using create_session which
        // sets a far-future expiry).
        let expired_token = uuid::Uuid::new_v4().to_string();
        crate::models::session::insert(
            &pool,
            &NewSession {
                token: expired_token.clone(),
                user_id: user.id,
                created_at: t - 7200,
                expires_at: t - 1,
            },
        )
        .await
        .expect("insert expired session");

        // Create a valid session via the service.
        let valid_token = auth
            .create_session(user.id)
            .await
            .expect("create valid session");

        let removed = auth.cleanup_expired().await.expect("cleanup");
        assert_eq!(removed, 1, "should remove exactly one expired session");

        // Valid token still works.
        assert!(auth.validate_session(&valid_token).await.is_ok());
        // Expired token does not.
        assert!(auth.validate_session(&expired_token).await.is_err());
    }
}
