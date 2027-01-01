//! Authentication service — session lifecycle and credential verification.
//! Password hashing and verification live in [`super::user::UserService`].

use crate::config::find_setting_def;
use crate::config_store::ConfigStore;
use crate::services::ServiceError;
use crate::util;
use crate::{DeviceId, SessionId, UserId};
use mariner_db::models::User;
use mariner_db::models::error::ModelError;
use mariner_db::models::profile::Profile;
use mariner_db::models::session::{self, NewSession, SessionWithUser, ValidatedSessionRow};
use mariner_db::write_actor::WriteActorHandle;
use sqlx::SqlitePool;
use std::sync::Arc;

/// Default session lifetime — 72 hours.
pub const DEFAULT_SESSION_EXPIRY_SECONDS: i64 = 72 * 3600;

/// How stale a session's last-seen stamp may get before the request path
/// records activity (1 minute), balancing accuracy against write traffic.
pub const SESSION_TOUCH_INTERVAL_SECONDS: i64 = 60;

/// A validated session: the authenticated user plus request-relevant state.
#[derive(Debug, Clone)]
pub struct ValidatedSession {
    pub user: User,
    pub profile: Profile,
    /// True while the session-scoped PIN override lifts the content restriction.
    pub pin_override_active: bool,
    pub session_id: SessionId,
    pub device_id: Option<DeviceId>,
    /// Last activity stamp; the middleware touches only when this is stale.
    pub last_seen_at: i64,
}

/// Manages session lifecycle: login, logout, middleware validation, cleanup.
#[derive(Debug, Clone)]
pub struct AuthService {
    pool: SqlitePool,
    write_actor: Option<WriteActorHandle>,
    /// Session lifetime in seconds — configurable via `[auth] session_expiry_hours`.
    session_expiry_seconds: i64,
    /// Runtime config store for the hot `auth.session_expiry_hours` override.
    config_store: Option<Arc<ConfigStore>>,
}

impl AuthService {
    /// Create a service with the default 72-hour session expiry.
    pub fn new(pool: SqlitePool) -> Self {
        Self {
            pool,
            write_actor: None,
            session_expiry_seconds: DEFAULT_SESSION_EXPIRY_SECONDS,
            config_store: None,
        }
    }

    /// Attach the write actor; called from main after `AppState` construction.
    pub fn with_write_actor(mut self, handle: WriteActorHandle) -> Self {
        self.write_actor = Some(handle);
        self
    }

    /// Private accessor so every write call site shares one error path.
    fn wa(&self) -> Result<&WriteActorHandle, ServiceError> {
        self.write_actor
            .as_ref()
            .ok_or(ServiceError::WriteActorNotConfigured)
    }

    /// Create an auth service with a custom session expiry duration (seconds).
    pub fn with_expiry(pool: SqlitePool, session_expiry_seconds: i64) -> Self {
        Self {
            pool,
            write_actor: None,
            session_expiry_seconds: session_expiry_seconds.max(60), // floor at 1 minute
            config_store: None,
        }
    }

    /// Attach the config store that enables the hot expiry override.
    pub fn with_config_store(mut self, store: Arc<ConfigStore>) -> Self {
        self.config_store = Some(store);
        self
    }

    pub fn session_expiry_seconds(&self) -> i64 {
        self.session_expiry_seconds
    }

    /// Effective expiry now: the hot DB override when present (new sessions
    /// only), otherwise the construction-time value.
    fn current_expiry_seconds(&self) -> i64 {
        if let Some(store) = &self.config_store
            && let Some(def) = find_setting_def("auth.session_expiry_hours")
            && let Some(hours) = store.get(def).as_u64()
        {
            return (hours as i64).max(1) * 3600;
        }
        self.session_expiry_seconds
    }

    /// Create a session and return its token for the caller to set as a cookie.
    /// The caller must have verified credentials already.
    pub async fn create_session(&self, user_id: UserId) -> Result<String, ServiceError> {
        let now = util::now_secs()?;
        let token = uuid::Uuid::new_v4().to_string();

        session::insert(
            self.wa()?,
            &NewSession {
                id: SessionId::new(),
                token: token.clone(),
                user_id,
                created_at: now,
                expires_at: now + self.current_expiry_seconds(),
            },
        )
        .await?;

        Ok(token)
    }

    /// Create a session linked to a device (login); the device link is a second write.
    pub async fn create_session_for_device(
        &self,
        user_id: UserId,
        device_id: DeviceId,
    ) -> Result<String, ServiceError> {
        let now = util::now_secs()?;
        let token = uuid::Uuid::new_v4().to_string();
        let id = SessionId::new();

        session::insert(
            self.wa()?,
            &NewSession {
                id: id.clone(),
                token: token.clone(),
                user_id,
                created_at: now,
                expires_at: now + self.current_expiry_seconds(),
            },
        )
        .await?;
        session::set_device(self.wa()?, &id, &device_id).await?;

        Ok(token)
    }

    pub(super) async fn redeem_device(
        &self,
        user_id: UserId,
        approver: SessionId,
        deadline: std::time::Instant,
    ) -> Result<Option<String>, ServiceError> {
        let token = uuid::Uuid::new_v4().to_string();
        let grant = session::DeviceGrant {
            approver,
            user_id,
            deadline,
            session_hash: mariner_db::TokenHash::from_raw(&token),
            device_hash: mariner_db::TokenHash::from_raw(&uuid::Uuid::new_v4().to_string()),
            lifetime_seconds: self.current_expiry_seconds(),
        };
        Ok(session::redeem_device(self.wa()?, grant)
            .await?
            .then_some(token))
    }

    /// Revoke every session except `keep_token`; returns the count revoked.
    pub async fn revoke_all_sessions_except(&self, keep_token: &str) -> Result<u64, ServiceError> {
        Ok(session::delete_all_except(self.wa()?, keep_token).await?)
    }

    /// List every session (expired included) with its owner's name.
    pub async fn list_sessions(
        &self,
        page: crate::PageWindow,
    ) -> Result<crate::Page<SessionWithUser>, ServiceError> {
        Ok(page.finish(session::list_all(&self.pool, page).await?))
    }

    /// List one account's own sessions (expired included).
    pub async fn list_sessions_for_user(
        &self,
        user_id: UserId,
        page: crate::PageWindow,
    ) -> Result<crate::Page<SessionWithUser>, ServiceError> {
        Ok(page.finish(session::list_for_user(&self.pool, user_id, page).await?))
    }

    /// Revoke a session by opaque id; the next request with its token fails.
    /// Unknown ids are `SessionNotFound`; an expired row is an idempotent no-op.
    pub async fn revoke_session_by_id(&self, id: SessionId) -> Result<(), ServiceError> {
        if session::find_by_id(&self.pool, id.clone()).await?.is_none() {
            return Err(ServiceError::Repository(ModelError::SessionNotFound(
                id.to_string(),
            )));
        }
        session::delete_by_id(self.wa()?, id).await?;
        Ok(())
    }

    /// Revoke one of the caller's own sessions. A foreign or unknown id is a
    /// not-found, so the owner cannot probe which session ids exist.
    pub async fn revoke_owned_session(
        &self,
        id: SessionId,
        owner: UserId,
    ) -> Result<(), ServiceError> {
        match session::find_by_id(&self.pool, id.clone()).await? {
            Some(row) if row.user_id == owner => {
                session::delete_by_id(self.wa()?, id).await?;
                Ok(())
            }
            _ => Err(ServiceError::Repository(ModelError::SessionNotFound(
                id.to_string(),
            ))),
        }
    }

    /// Validate a token and return the user plus session-level PIN state; a
    /// missing, expired, or deleted-user token is an error. One JOIN lookup;
    /// `password_hash` and PIN state are omitted because handlers re-read them.
    pub async fn validate_session(&self, token: &str) -> Result<ValidatedSession, ServiceError> {
        // The JOIN lives in the session repo, co-located with its tables.
        let row = session::find_valid_with_user(&self.pool, token)
            .await?
            .ok_or(ServiceError::Repository(ModelError::InvalidCredentials))?;

        Ok(row.into())
    }

    /// Lift the content restriction for the rest of this session and return the
    /// override expiry; `InvalidCredentials` if the session is missing/expired.
    pub async fn activate_pin_override(&self, token: &str) -> Result<i64, ServiceError> {
        Ok(session::activate_pin_override(&self.pool, self.wa()?, token).await?)
    }

    /// Destroy a session (logout); idempotent when the token is already gone.
    pub async fn destroy_session(&self, token: &str) -> Result<(), ServiceError> {
        Ok(session::delete(self.wa()?, token).await?)
    }

    /// Record activity, but at most once per [`SESSION_TOUCH_INTERVAL_SECONDS`]
    /// so the write lane stays quiet.
    pub async fn touch_session(
        &self,
        id: &SessionId,
        last_seen_at: i64,
        now: i64,
    ) -> Result<(), ServiceError> {
        if now.saturating_sub(last_seen_at) < SESSION_TOUCH_INTERVAL_SECONDS {
            return Ok(());
        }
        Ok(session::touch(self.wa()?, id, now).await?)
    }

    /// Destroy all sessions for a user (password change, account deletion).
    pub async fn destroy_user_sessions(&self, user_id: UserId) -> Result<u64, ServiceError> {
        Ok(session::delete_by_user(self.wa()?, user_id).await?)
    }

    /// Delete expired sessions; called periodically by the cleanup task.
    pub async fn cleanup_expired(&self) -> Result<u64, ServiceError> {
        Ok(session::delete_expired(self.wa()?).await?)
    }
}

/// The repo's validated-session row mapped to the service type. Excludes
/// `password_hash` and PIN state, which handlers re-read when needed.
impl From<ValidatedSessionRow> for ValidatedSession {
    fn from(r: ValidatedSessionRow) -> Self {
        ValidatedSession {
            user: User {
                id: r.id.clone(),
                username: r.username,
                // Login verifies through `UserService`, not this snapshot.
                password_hash: String::new(),
                display_name: r.display_name,
                is_admin: r.is_admin,
                // PIN state excluded — the PIN override handler re-reads fresh.
                pin_hash: None,
                pin_failed_attempts: 0,
                pin_locked_until: None,
                created_at: r.created_at,
                updated_at: r.updated_at,
            },
            profile: Profile {
                id: r.profile_id,
                user_id: r.id,
                display_name: r.profile_display_name,
                // Stored tokens are written only through `ProfileKind::as_str`.
                kind: crate::profile::parse_stored_kind(&r.profile_kind),
                avatar_key: r.profile_avatar_key,
                theme_id: r.profile_theme_id,
                max_content_rating: r.max_content_rating,
                created_at: r.profile_created_at,
                updated_at: r.profile_updated_at,
            },
            pin_override_active: r.pin_override_active,
            session_id: r.session_id,
            device_id: r.device_id,
            last_seen_at: r.last_seen_at,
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

        let before = auth.validate_session(&token).await.expect("validate");
        assert!(!before.pin_override_active);

        let session = mariner_db::models::session::find_by_token(&db.pool, &token)
            .await
            .expect("find session")
            .expect("session exists");
        let override_expiry = auth
            .activate_pin_override(&token)
            .await
            .expect("activate override");
        assert_eq!(override_expiry, session.expires_at);

        let after = auth.validate_session(&token).await.expect("validate");
        assert!(after.pin_override_active, "override should be active");

        // A new session does not inherit the override; it is session-scoped.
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

        let user = test_support::seed_user(&db.handle, "admin3", true).await;

        // Insert an expired session directly; create_session would set a future expiry.
        let expired_token = uuid::Uuid::new_v4().to_string();
        mariner_db::models::session::insert(
            &db.handle,
            &NewSession {
                id: crate::SessionId::new(),
                token: expired_token.clone(),
                user_id: user.id.clone(),
                created_at: t - 7200,
                expires_at: t - 1,
            },
        )
        .await
        .expect("insert expired session");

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

    #[tokio::test]
    async fn own_sessions_are_scoped_and_foreign_revoke_is_not_found() {
        let db = test_support::test_db().await;
        let auth = AuthService::new(db.pool.clone()).with_write_actor(db.handle.clone());
        let a = test_support::seed_user(&db.handle, "owner", false).await;
        let b = test_support::seed_user(&db.handle, "other", false).await;
        let token_a = auth.create_session(a.id.clone()).await.expect("session a");
        let _token_b = auth.create_session(b.id.clone()).await.expect("session b");

        let rows = auth
            .list_sessions_for_user(a.id.clone(), crate::PageWindow::default())
            .await
            .expect("list own");
        assert_eq!(rows.items.len(), 1);
        assert_eq!(rows.items[0].user_id, a.id);

        let session_a = mariner_db::models::session::find_by_token(&db.pool, &token_a)
            .await
            .expect("find session")
            .expect("exists");

        // Someone else revoking it is a not-found, and the session survives.
        let err = auth
            .revoke_owned_session(session_a.id.clone(), b.id.clone())
            .await
            .expect_err("foreign revoke must fail");
        assert!(
            matches!(
                err,
                ServiceError::Repository(ModelError::SessionNotFound(_))
            ),
            "got {err:?}"
        );
        assert!(auth.validate_session(&token_a).await.is_ok());

        auth.revoke_owned_session(session_a.id, a.id)
            .await
            .expect("owner revoke");
        assert!(auth.validate_session(&token_a).await.is_err());
    }
}
