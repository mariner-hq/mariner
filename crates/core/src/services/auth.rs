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
use crate::write_actor::WriteActorHandle;
use sqlx::SqlitePool;

/// Default session lifetime — 72 hours (3 days). Used when the caller
/// does not provide an explicit expiry.
pub const DEFAULT_SESSION_EXPIRY_SECONDS: i64 = 72 * 3600;

/// Result of validating a session token: the authenticated user plus the
/// session-level state relevant to request handling.
#[derive(Debug, Clone)]
pub struct ValidatedSession {
    /// The authenticated user.
    pub user: User,
    /// True while the session-scoped PIN override (MAR-034) is active — the
    /// user's content restriction is lifted for this session.
    pub pin_override_active: bool,
}

/// Manages authentication sessions — login, logout, middleware validation,
/// and background cleanup.
#[derive(Debug, Clone)]
pub struct AuthService {
    pool: SqlitePool,
    write_actor: Option<WriteActorHandle>,
    /// Session lifetime in seconds — configurable via `[auth] session_expiry_hours`.
    session_expiry_seconds: i64,
}

impl AuthService {
    /// Create an auth service backed by the given pool with the default
    /// session expiry (72 hours).
    pub fn new(pool: SqlitePool) -> Self {
        Self {
            pool,
            write_actor: None,
            session_expiry_seconds: DEFAULT_SESSION_EXPIRY_SECONDS,
        }
    }

    /// Attach a WriteActor handle. Called from main.rs after AppState
    /// construction.
    pub fn with_write_actor(mut self, handle: WriteActorHandle) -> Self {
        self.write_actor = Some(handle);
        self
    }

    /// Private accessor — all write call sites use this instead of directly
    /// referencing `self.write_actor`.
    #[allow(dead_code)]
    fn wa(&self) -> &WriteActorHandle {
        self.write_actor
            .as_ref()
            .expect("write_actor not set — call with_write_actor() before any write")
    }

    /// Create an auth service with a custom session expiry duration (seconds).
    pub fn with_expiry(pool: SqlitePool, session_expiry_seconds: i64) -> Self {
        Self {
            pool,
            write_actor: None,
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

    /// Validate a session token and return the authenticated user plus the
    /// session's PIN-override state.
    /// Returns an error if the token is missing, expired, or belongs to a
    /// user that no longer exists.
    ///
    /// Uses a single JOIN query rather than two separate lookups.
    ///
    /// Only fetches the user columns needed by every handler. Excludes
    /// `password_hash` (never consumed from the middleware snapshot — login
    /// goes through `UserService::verify_credentials` directly) and PIN
    /// state (the PIN override handler re-reads a fresh user row, MAR-034).
    pub async fn validate_session(&self, token: &str) -> Result<ValidatedSession, ServiceError> {
        let row = sqlx::query_as::<_, ValidatedSessionRow>(
            "SELECT u.id, u.username, u.display_name, u.is_admin, \
                    u.max_content_rating, \
                    u.created_at, u.updated_at, \
                    CASE WHEN s.pin_override_expires_at IS NOT NULL \
                          AND s.pin_override_expires_at > unixepoch() \
                         THEN 1 ELSE 0 END AS pin_override_active \
             FROM sessions s JOIN users u ON s.user_id = u.id \
             WHERE s.token = ?1 AND s.expires_at > unixepoch()",
        )
        .bind(token)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| ServiceError::Repository(ModelError::DatabaseError(e.to_string())))?
        .ok_or(ServiceError::Repository(ModelError::InvalidCredentials))?;

        Ok(row.into())
    }

    /// Activate the session-scoped PIN override (MAR-034): the user's
    /// content restriction is lifted for the remainder of this session.
    /// Returns the override expiry timestamp (the session's own `expires_at`).
    /// Errors with `InvalidCredentials` if the session is missing/expired.
    pub async fn activate_pin_override(&self, token: &str) -> Result<i64, ServiceError> {
        Ok(session::activate_pin_override(&self.pool, token).await?)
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

/// Row type for [`AuthService::validate_session`]'s JOIN.
///
/// Deliberately excludes `password_hash` (login goes through
/// `UserService::verify_credentials` directly, not the middleware snapshot),
/// `pin_hash`, `pin_failed_attempts`, and `pin_locked_until`
/// (the PIN override handler re-reads a fresh user row — MAR-034).
#[derive(sqlx::FromRow)]
struct ValidatedSessionRow {
    id: UserId,
    username: String,
    display_name: Option<String>,
    is_admin: bool,
    max_content_rating: Option<String>,
    created_at: i64,
    updated_at: i64,
    pin_override_active: bool,
}

impl From<ValidatedSessionRow> for ValidatedSession {
    fn from(r: ValidatedSessionRow) -> Self {
        ValidatedSession {
            user: User {
                id: r.id,
                username: r.username,
                // password_hash excluded from the hot query — login verifies
                // credentials through `UserService`, not the middleware snapshot.
                password_hash: String::new(),
                display_name: r.display_name,
                is_admin: r.is_admin,
                max_content_rating: r.max_content_rating,
                // PIN state excluded — the PIN override handler re-reads fresh.
                pin_hash: None,
                pin_failed_attempts: 0,
                pin_locked_until: None,
                created_at: r.created_at,
                updated_at: r.updated_at,
            },
            pin_override_active: r.pin_override_active,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::user::UserService;
    use crate::test_support;

    #[tokio::test]
    async fn create_and_validate_session_round_trips() {
        let db = test_support::test_db().await;
        let user_svc = UserService::new(db.pool.clone()).with_write_actor(db.handle.clone());
        let auth = AuthService::new(db.pool.clone()).with_write_actor(db.handle.clone());

        let user = user_svc
            .register_first_admin("admin", "hunter22", None)
            .await
            .expect("register admin");

        let token = auth
            .create_session(user.id.clone())
            .await
            .expect("create session");

        let validated = auth
            .validate_session(&token)
            .await
            .expect("validate session");
        assert_eq!(validated.user.id, user.id);
        assert!(
            !validated.pin_override_active,
            "fresh sessions have no PIN override"
        );
    }

    #[tokio::test]
    async fn validate_nonexistent_token_returns_error() {
        let db = test_support::test_db().await;
        let auth = AuthService::new(db.pool.clone()).with_write_actor(db.handle.clone());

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
        let db = test_support::test_db().await;
        let user_svc = UserService::new(db.pool.clone()).with_write_actor(db.handle.clone());
        let auth = AuthService::new(db.pool.clone()).with_write_actor(db.handle.clone());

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
    async fn activate_pin_override_lifts_until_session_expiry() {
        let db = test_support::test_db().await;
        let user_svc = UserService::new(db.pool.clone()).with_write_actor(db.handle.clone());
        let auth = AuthService::new(db.pool.clone()).with_write_actor(db.handle.clone());

        let user = user_svc
            .register_first_admin("pinuser", "hunter22", None)
            .await
            .expect("register");
        let token = auth
            .create_session(user.id.clone())
            .await
            .expect("create session");

        // No override before PIN entry.
        let before = auth.validate_session(&token).await.expect("validate");
        assert!(!before.pin_override_active);

        // Activating the override returns the session's own expiry.
        let session = crate::models::session::find_by_token(&db.pool, &token)
            .await
            .expect("find session")
            .expect("session exists");
        let override_expiry = auth
            .activate_pin_override(&token)
            .await
            .expect("activate override");
        assert_eq!(override_expiry, session.expires_at);

        // The same session now reports the override as active.
        let after = auth.validate_session(&token).await.expect("validate");
        assert!(after.pin_override_active, "override should be active");

        // A brand-new session does not inherit the override (MAR-034: the
        // override is session-scoped; the restriction returns on a new session).
        let token2 = auth.create_session(user.id).await.expect("second session");
        let fresh = auth.validate_session(&token2).await.expect("validate");
        assert!(!fresh.pin_override_active);
    }

    #[tokio::test]
    async fn activate_pin_override_on_missing_session_fails() {
        let db = test_support::test_db().await;
        let auth = AuthService::new(db.pool.clone()).with_write_actor(db.handle.clone());

        let err = auth
            .activate_pin_override("not-a-real-token")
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
    async fn cleanup_expired_removes_old_sessions() {
        let db = test_support::test_db().await;
        let auth = AuthService::new(db.pool.clone()).with_write_actor(db.handle.clone());
        let t = test_support::now_secs();

        let user = test_support::seed_user(&db.handle, &db.pool, "admin3", true).await;

        // Manually insert an expired session (not using create_session which
        // sets a far-future expiry).
        let expired_token = uuid::Uuid::new_v4().to_string();
        crate::models::session::insert(
            &db.pool,
            &NewSession {
                token: expired_token.clone(),
                user_id: user.id.clone(),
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
