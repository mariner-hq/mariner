//! User management service — account CRUD, password hashing, credential verification.
//! Session management is delegated to [`super::auth::AuthService`].

use crate::profile::{ProfileKind, validate_avatar_key};
use crate::services::ServiceError;
use crate::util;
use crate::{LibraryId, UserId};
use argon2::{
    Argon2,
    password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString, rand_core::OsRng},
};
use mariner_db::models::download;
use mariner_db::models::error::ModelError;
use mariner_db::models::profile::{self, Profile};
use mariner_db::models::session;
use mariner_db::models::user::{self, NewUser, User};
use mariner_db::models::user_library;
use mariner_db::write_actor::WriteActorHandle;
use sqlx::SqlitePool;

/// One account in the admin directory, independent of session pagination.
pub struct UserListing {
    pub user: User,
    pub profile: Profile,
    pub last_seen_at: Option<i64>,
}

#[derive(Debug, Clone)]
pub struct UserService {
    pool: SqlitePool,
    write_actor: Option<WriteActorHandle>,
    pin_lockout_seconds: i64,
}

pub const MIN_PASSWORD_LENGTH: usize = 8;

pub const MAX_PIN_ATTEMPTS: i64 = 5;

pub const DEFAULT_PIN_LOCKOUT_SECONDS: i64 = 300;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PinCheck {
    /// Correct PIN; the caller may lift the restriction for the session.
    Valid,
    /// Wrong PIN; the caller rejects the request, further attempts are allowed.
    Invalid,
    /// Locked out; `retry_after_seconds` is the wait before retrying.
    Locked { retry_after_seconds: i64 },
}

#[derive(Clone)]
pub struct CreateUserParams {
    pub username: String,
    pub password: String,
    pub display_name: Option<String>,
    pub is_admin: bool,
    pub kind: ProfileKind,
    pub avatar_key: Option<String>,
}

/// `display_name`, `is_admin`, `max_content_rating`, and `pin` are full-replace.
/// `kind`/`avatar_key` keep the current value when `None`; avatars are cleared from `/profile`.
#[derive(Clone)]
pub struct UpdateUserParams {
    pub display_name: Option<String>,
    pub is_admin: bool,
    pub max_content_rating: Option<String>,
    pub pin: Option<String>,
    pub kind: Option<ProfileKind>,
    pub avatar_key: Option<String>,
}

impl UserService {
    pub fn new(pool: SqlitePool) -> Self {
        Self {
            pool,
            write_actor: None,
            pin_lockout_seconds: DEFAULT_PIN_LOCKOUT_SECONDS,
        }
    }

    /// Attach the actor that library-access writes route through (called from `main.rs`).
    pub fn with_write_actor(mut self, handle: WriteActorHandle) -> Self {
        self.write_actor = Some(handle);
        self
    }

    fn wa(&self) -> Result<&WriteActorHandle, ServiceError> {
        self.write_actor
            .as_ref()
            .ok_or(ServiceError::WriteActorNotConfigured)
    }

    pub fn with_pin_lockout_seconds(pool: SqlitePool, seconds: i64) -> Self {
        Self {
            pool,
            write_actor: None,
            pin_lockout_seconds: seconds.max(1),
        }
    }

    /// Hash with Argon2id to a PHC string. Argon2 is deliberately CPU-heavy
    /// (~64 MiB), so it runs on the blocking pool, not an async worker.
    async fn hash_password(password: &str) -> Result<String, ServiceError> {
        let password = password.to_owned();
        tokio::task::spawn_blocking(move || {
            let salt = SaltString::generate(&mut OsRng);
            Argon2::default()
                .hash_password(password.as_bytes(), &salt)
                .map(|hash| hash.to_string())
                .map_err(|e| {
                    ServiceError::Repository(ModelError::DatabaseError(format!(
                        "password hashing failed: {e}"
                    )))
                })
        })
        .await
        .map_err(|e| {
            ServiceError::Repository(ModelError::DatabaseError(format!(
                "password hashing task failed: {e}"
            )))
        })?
    }

    /// Verify against a PHC hash on the blocking pool.
    async fn verify_password(password: &str, hash: &str) -> Result<bool, ServiceError> {
        let password = password.to_owned();
        let hash = hash.to_owned();
        tokio::task::spawn_blocking(move || {
            let parsed = PasswordHash::new(&hash).map_err(|e| {
                ServiceError::Repository(ModelError::DatabaseError(format!(
                    "invalid password hash: {e}"
                )))
            })?;
            Ok(Argon2::default()
                .verify_password(password.as_bytes(), &parsed)
                .is_ok())
        })
        .await
        .map_err(|e| {
            ServiceError::Repository(ModelError::DatabaseError(format!(
                "password verification task failed: {e}"
            )))
        })?
    }

    fn validate_password(password: &str) -> Result<(), ServiceError> {
        if password.len() < MIN_PASSWORD_LENGTH {
            return Err(ServiceError::Repository(ModelError::InvalidFieldValue {
                field_name: "password".into(),
                message: format!(
                    "password must be at least {} characters",
                    MIN_PASSWORD_LENGTH
                ),
            }));
        }
        Ok(())
    }

    /// A PIN is 4–8 ASCII digits, separate from the account password.
    fn validate_pin(pin: &str) -> Result<(), ServiceError> {
        if !(4..=8).contains(&pin.len()) || !pin.bytes().all(|b| b.is_ascii_digit()) {
            return Err(ServiceError::Repository(ModelError::InvalidFieldValue {
                field_name: "pin".into(),
                message: "pin must be 4-8 digits".into(),
            }));
        }
        Ok(())
    }

    pub async fn registration_open(&self) -> Result<bool, ServiceError> {
        Ok(user::count(&self.pool).await? == 0)
    }

    /// Register the first admin; only succeeds while no users exist. Later
    /// accounts go through [`Self::create_user`].
    pub async fn register_first_admin(
        &self,
        username: &str,
        password: &str,
        display_name: Option<&str>,
    ) -> Result<User, ServiceError> {
        if !self.registration_open().await? {
            return Err(ServiceError::Repository(ModelError::RegistrationClosed));
        }

        Self::validate_password(password)?;
        // The username fallback must not bypass the display-name length cap.
        crate::profile::validate_display_name(display_name.unwrap_or(username))?;

        let now = util::now_secs()?;
        let password_hash = Self::hash_password(password).await?;

        let user = user::insert_first_admin(
            self.wa()?,
            &NewUser {
                username: username.to_owned(),
                password_hash,
                display_name: display_name.map(|s| s.to_owned()),
                is_admin: true,
                created_at: now,
                updated_at: now,
            },
        )
        .await?;

        tracing::info!(
            user_id = %user.id,
            username = %user.username,
            "first admin account created"
        );

        Ok(user)
    }

    /// Verify a username/password pair. "No such user" and "wrong password" return
    /// the same error, and both paths always run Argon2id, to block enumeration.
    pub async fn verify_credentials(
        &self,
        username: &str,
        password: &str,
    ) -> Result<User, ServiceError> {
        // A fixed well-formed hash that never matches but costs the same to verify.
        const DUMMY_HASH: &str =
            "$argon2id$v=19$m=65536,t=3,p=4$MDAwMDAwMDAwMDAwMDAwMA$MDAwMDAwMDAwMDAwMDAwMA";

        let user = match user::find_by_username(&self.pool, username).await {
            Ok(u) => Some(u),
            Err(ModelError::UserNotFound(_)) => None,
            Err(e) => return Err(e.into()),
        };

        // OIDC-only accounts have an empty hash — reject instead of letting
        // PasswordHash::new("") fail with a 500.
        if user.as_ref().is_some_and(|u| u.password_hash.is_empty()) {
            return Err(ServiceError::Repository(ModelError::InvalidCredentials));
        }

        let hash = match user.as_ref() {
            Some(u) => u.password_hash.as_str(),
            None => DUMMY_HASH,
        };

        let valid = Self::verify_password(password, hash).await?;
        match user {
            Some(u) if valid => Ok(u),
            _ => Err(ServiceError::Repository(ModelError::InvalidCredentials)),
        }
    }

    /// Create a standard-profile user; the caller must be an admin.
    pub async fn create_user(
        &self,
        username: &str,
        password: &str,
        display_name: Option<&str>,
        is_admin: bool,
    ) -> Result<User, ServiceError> {
        let (user, _profile) = self
            .create_user_with_profile(CreateUserParams {
                username: username.to_owned(),
                password: password.to_owned(),
                display_name: display_name.map(str::to_owned),
                is_admin,
                kind: ProfileKind::Standard,
                avatar_key: None,
            })
            .await?;
        Ok(user)
    }

    /// Create the account and profile in one atomic write, validating the persona
    /// and avatar first; returns both rows so the caller needs no second read.
    pub async fn create_user_with_profile(
        &self,
        params: CreateUserParams,
    ) -> Result<(User, Profile), ServiceError> {
        Self::validate_password(&params.password)?;
        let display_name = params
            .display_name
            .clone()
            .unwrap_or_else(|| params.username.clone());
        crate::profile::validate_display_name(&display_name)?;
        if let Some(key) = params.avatar_key.as_deref() {
            validate_avatar_key(key)?;
        }

        let now = util::now_secs()?;
        let password_hash = Self::hash_password(&params.password).await?;
        let profile_display_name = params
            .display_name
            .clone()
            .unwrap_or_else(|| params.username.clone());

        let (user, profile) = user::insert_with_profile(
            self.wa()?,
            &NewUser {
                username: params.username.clone(),
                password_hash,
                display_name: params.display_name.clone(),
                is_admin: params.is_admin,
                created_at: now,
                updated_at: now,
            },
            &profile_display_name,
            params.kind,
            params.avatar_key.clone(),
        )
        .await?;

        tracing::info!(
            user_id = %user.id,
            username = %user.username,
            is_admin = params.is_admin,
            kind = %params.kind,
            "user account created"
        );

        Ok((user, profile))
    }

    /// Change the password after verifying the current one; session-boundary
    /// callers should use [`Self::change_password_and_revoke_sessions`].
    pub async fn change_password(
        &self,
        id: UserId,
        current_password: &str,
        new_password: &str,
    ) -> Result<(), ServiceError> {
        let user = user::find_by_id(&self.pool, id.clone()).await?;

        // OIDC-only accounts have no password to change with.
        if user.password_hash.is_empty()
            || !Self::verify_password(current_password, &user.password_hash).await?
        {
            return Err(ServiceError::Repository(ModelError::InvalidCredentials));
        }

        Self::validate_password(new_password)?;
        let password_hash = Self::hash_password(new_password).await?;
        user::update_password(self.wa()?, id.clone(), &password_hash).await?;

        tracing::info!(user_id = %id, "password changed");
        Ok(())
    }

    /// Change the password and revoke every other session, keeping `keep_token`.
    /// The eviction rule lives here, not in the transport layer.
    pub async fn change_password_and_revoke_sessions(
        &self,
        id: UserId,
        current_password: &str,
        new_password: &str,
        keep_token: &str,
    ) -> Result<u64, ServiceError> {
        self.change_password(id.clone(), current_password, new_password)
            .await?;
        let revoked = session::delete_for_user_except(self.wa()?, id, keep_token).await?;
        Ok(revoked)
    }

    pub async fn find_by_id(&self, id: UserId) -> Result<User, ServiceError> {
        Ok(user::find_by_id(&self.pool, id).await?)
    }

    pub async fn find_by_username(&self, username: &str) -> Result<User, ServiceError> {
        Ok(user::find_by_username(&self.pool, username).await?)
    }

    pub async fn list_users(&self) -> Result<Vec<User>, ServiceError> {
        Ok(user::find_all(&self.pool).await?)
    }

    pub async fn admin_directory(&self) -> Result<Vec<UserListing>, ServiceError> {
        let accounts = self.list_users_with_profiles().await?;
        let activity = session::last_active_by_user(&self.pool).await?;
        Ok(accounts
            .into_iter()
            .map(|(user, profile)| UserListing {
                last_seen_at: activity.get(&user.id).copied(),
                user,
                profile,
            })
            .collect())
    }

    /// Every account paired with its profile in two scans.
    pub async fn list_users_with_profiles(&self) -> Result<Vec<(User, Profile)>, ServiceError> {
        let users = user::find_all(&self.pool).await?;
        let profiles = profile::find_all(&self.pool).await?;
        let mut by_user: std::collections::HashMap<UserId, Profile> = profiles
            .into_iter()
            .map(|p| (p.user_id.clone(), p))
            .collect();
        users
            .into_iter()
            .map(|user| {
                let profile = by_user.remove(&user.id).ok_or_else(|| {
                    // A missing profile for an existing account is an internal
                    // invariant breach, not a client 404.
                    ServiceError::Repository(ModelError::DatabaseError(format!(
                        "account {} is missing its profile",
                        user.id
                    )))
                })?;
                Ok((user, profile))
            })
            .collect()
    }

    pub async fn find_by_id_with_profile(
        &self,
        id: UserId,
    ) -> Result<(User, Profile), ServiceError> {
        let user = user::find_by_id(&self.pool, id.clone()).await?;
        let profile = profile::find_by_user_id(&self.pool, id).await?;
        Ok((user, profile))
    }

    /// Aggregate watch stats for one user — the light self-service view.
    pub async fn watch_stats(
        &self,
        user_id: UserId,
    ) -> Result<mariner_db::models::UserWatchStats, ServiceError> {
        Ok(mariner_db::models::playback_state::stats_for_user(&self.pool, user_id).await?)
    }

    /// Rich watch stats for one user, for the admin Stats tab.
    pub async fn admin_watch_stats(
        &self,
        user_id: UserId,
    ) -> Result<mariner_db::models::AdminUserWatchStats, ServiceError> {
        Ok(mariner_db::models::playback_state::admin_stats_for_user(&self.pool, user_id).await?)
    }

    /// Delete the account and its data; the caller must be an admin. Refuses the
    /// last admin, and the handler separately refuses self-deletion.
    pub async fn delete_user(&self, id: UserId) -> Result<(), ServiceError> {
        // Verify existence first so a missing user is UserNotFound, not an FK error.
        let user = user::find_by_id(&self.pool, id.clone()).await?;
        if user.is_admin && self.admin_count().await? <= 1 {
            return Err(ServiceError::Repository(ModelError::LastAdminLocked(
                "cannot delete the last admin account".into(),
            )));
        }

        // Remove cached download files first: the FK cleans rows on CASCADE but
        // not the files on disk, which would leak forever.
        let downloads = download::find_by_user_id(&self.pool, id.clone()).await?;
        for d in &downloads {
            let Some(file_path) = d.file_path.clone() else {
                continue;
            };
            let path = std::path::PathBuf::from(file_path);
            tokio::task::spawn_blocking(move || {
                let _ = std::fs::remove_file(&path);
            })
            .await
            .map_err(|e| {
                ServiceError::Repository(ModelError::DatabaseError(format!(
                    "download cleanup task failed: {e}"
                )))
            })?;
        }

        user::delete(self.wa()?, id.clone()).await?;

        tracing::info!(user_id = %id, "user account deleted");
        Ok(())
    }

    async fn admin_count(&self) -> Result<i64, ServiceError> {
        Ok(user::count_admins(&self.pool).await?)
    }

    /// Update account fields and parental controls (admin-only).
    pub async fn update_user(
        &self,
        id: UserId,
        display_name: Option<&str>,
        is_admin: bool,
        max_content_rating: Option<&str>,
        pin: Option<&str>,
    ) -> Result<User, ServiceError> {
        let (user, _profile) = self
            .update_user_with_profile(
                id,
                UpdateUserParams {
                    display_name: display_name.map(str::to_owned),
                    is_admin,
                    max_content_rating: max_content_rating.map(str::to_owned),
                    pin: pin.map(str::to_owned),
                    kind: None,
                    avatar_key: None,
                },
            )
            .await?;
        Ok(user)
    }

    /// Edit the account and profile in one atomic write; `kind`/`avatar_key`
    /// keep their current value when `None`. Returns both rows.
    pub async fn update_user_with_profile(
        &self,
        id: UserId,
        params: UpdateUserParams,
    ) -> Result<(User, Profile), ServiceError> {
        let existing = user::find_by_id(&self.pool, id.clone()).await?;

        // Never demote the last admin: first-run registration is closed once any
        // user exists, so this bricks the server with no recovery path.
        if existing.is_admin && !params.is_admin && self.admin_count().await? <= 1 {
            return Err(ServiceError::Repository(ModelError::LastAdminLocked(
                "cannot demote the last admin account".into(),
            )));
        }

        let max_content_rating = match params.max_content_rating.as_deref() {
            Some(raw) => Some(crate::parental::validate_max_content_rating(raw).map_err(
                |message| {
                    ServiceError::Repository(ModelError::InvalidFieldValue {
                        field_name: "max_content_rating".into(),
                        message,
                    })
                },
            )?),
            None => None,
        };

        if let Some(pin) = params.pin.as_deref() {
            Self::validate_pin(pin)?;
        }
        let pin_hash = match params.pin.as_deref() {
            Some(pin) => Some(Self::hash_password(pin).await?),
            None => None,
        };

        let existing_profile = profile::find_by_user_id(&self.pool, id.clone()).await?;
        if let Some(key) = params.avatar_key.as_deref() {
            validate_avatar_key(key)?;
        }
        let profile_display_name = params
            .display_name
            .clone()
            .unwrap_or_else(|| existing.username.clone());
        // The username fallback must not bypass the display-name length cap.
        crate::profile::validate_display_name(&profile_display_name)?;
        let kind = params.kind.unwrap_or(existing_profile.kind);
        let avatar_key = params
            .avatar_key
            .clone()
            .or_else(|| existing_profile.avatar_key.clone());

        user::update_with_profile(
            self.wa()?,
            &mariner_db::models::user::UpdateUserWithProfile {
                user_id: id.clone(),
                display_name: params.display_name.clone(),
                is_admin: params.is_admin,
                pin_hash,
                profile_id: existing_profile.id.clone(),
                profile_display_name,
                profile_kind: kind,
                profile_avatar_key: avatar_key,
                profile_max_content_rating: max_content_rating,
            },
        )
        .await?;

        let user = user::find_by_id(&self.pool, id.clone()).await?;
        let profile = profile::find_by_id(&self.pool, existing_profile.id).await?;

        tracing::info!(user_id = %id, "user profile updated");
        Ok((user, profile))
    }

    /// Verify a PIN with per-account lockout: [`MAX_PIN_ATTEMPTS`] wrong tries lock
    /// it for `pin_lockout_seconds` (re-login cannot reset), and the failure state
    /// is re-read here so the decision uses the latest attempts. No PIN -> `Invalid`.
    pub async fn verify_pin(&self, user: &User, pin: &str) -> Result<PinCheck, ServiceError> {
        let now = util::now_secs()?;
        let fresh = user::find_by_id(&self.pool, user.id.clone()).await?;

        if let Some(until) = fresh.pin_locked_until {
            if until > now {
                return Ok(PinCheck::Locked {
                    retry_after_seconds: until - now,
                });
            }
            // Lock expired — clear it and start a fresh attempt window.
            user::clear_pin_failures(self.wa()?, fresh.id.clone()).await?;
        }

        let Some(hash) = fresh.pin_hash.as_deref() else {
            return Ok(PinCheck::Invalid);
        };

        if Self::verify_password(pin, hash).await? {
            user::clear_pin_failures(self.wa()?, fresh.id.clone()).await?;
            return Ok(PinCheck::Valid);
        }

        let attempts = user::record_pin_failure(&self.pool, self.wa()?, fresh.id.clone()).await?;
        if attempts >= MAX_PIN_ATTEMPTS {
            user::set_pin_locked(self.wa()?, fresh.id, Some(now + self.pin_lockout_seconds))
                .await?;
            return Ok(PinCheck::Locked {
                retry_after_seconds: self.pin_lockout_seconds,
            });
        }
        Ok(PinCheck::Invalid)
    }

    /// Grant library access; the caller must be an admin.
    pub async fn grant_library(
        &self,
        user_id: UserId,
        library_id: LibraryId,
    ) -> Result<(), ServiceError> {
        user::find_by_id(&self.pool, user_id.clone()).await?;
        let wa = self
            .write_actor
            .as_ref()
            .ok_or(ServiceError::WriteActorNotConfigured)?;
        Ok(user_library::grant(wa, user_id, library_id).await?)
    }

    pub async fn revoke_library(
        &self,
        user_id: UserId,
        library_id: LibraryId,
    ) -> Result<(), ServiceError> {
        let wa = self
            .write_actor
            .as_ref()
            .ok_or(ServiceError::WriteActorNotConfigured)?;
        Ok(user_library::revoke(wa, user_id, library_id).await?)
    }

    pub async fn set_libraries(
        &self,
        user_id: UserId,
        library_ids: &[LibraryId],
    ) -> Result<(), ServiceError> {
        user::find_by_id(&self.pool, user_id.clone()).await?;
        let wa = self
            .write_actor
            .as_ref()
            .ok_or(ServiceError::WriteActorNotConfigured)?;
        Ok(user_library::set_libraries(wa, user_id, library_ids).await?)
    }

    /// Library IDs explicitly granted to the user. Admins see everything, so
    /// callers should not rely on this for them.
    pub async fn user_libraries(&self, user_id: UserId) -> Result<Vec<LibraryId>, ServiceError> {
        Ok(user_library::find_for_user(&self.pool, user_id).await?)
    }

    /// Explicit cleanup kept for future use; the schema already cascades on delete.
    #[allow(dead_code)]
    pub(crate) async fn delete_user_libraries(&self, user_id: UserId) -> Result<(), ServiceError> {
        let wa = self
            .write_actor
            .as_ref()
            .ok_or(ServiceError::WriteActorNotConfigured)?;
        Ok(user_library::delete_by_user(wa, user_id).await?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support;
    use mariner_db::models::library::LibraryType;

    #[tokio::test]
    async fn password_too_short_rejected() {
        let db = test_support::test_db().await;
        let svc = UserService::new(db.pool.clone()).with_write_actor(db.handle.clone());

        let err = svc
            .register_first_admin("admin", "short", None)
            .await
            .expect_err("short password should be rejected");
        assert!(
            matches!(&err, ServiceError::Repository(ModelError::InvalidFieldValue { field_name, .. }) if field_name == "password"),
            "expected InvalidFieldValue for password, got {err:?}"
        );
    }

    #[tokio::test]
    async fn password_minimum_length_accepted() {
        let db = test_support::test_db().await;
        let svc = UserService::new(db.pool.clone()).with_write_actor(db.handle.clone());

        let user = svc
            .register_first_admin("admin", "12345678", None)
            .await
            .expect("8-char password should be accepted");
        assert!(user.is_admin);
    }

    #[tokio::test]
    async fn first_run_registration_succeeds_when_no_users_exist() {
        let db = test_support::test_db().await;
        let svc = UserService::new(db.pool.clone()).with_write_actor(db.handle.clone());

        let user = svc
            .register_first_admin("admin", "secret123", Some("Admin User"))
            .await
            .expect("first admin registration");

        assert_eq!(user.username, "admin");
        assert_eq!(user.display_name, Some("Admin User".to_owned()));
        assert!(user.is_admin, "first user must be an admin");
        assert!(
            user.password_hash.starts_with("$argon2id$"),
            "password should be hashed with Argon2id"
        );
    }

    #[tokio::test]
    async fn concurrent_registration_creates_one_admin_and_profile() {
        let db = test_support::test_db().await;
        let svc = UserService::new(db.pool.clone()).with_write_actor(db.handle.clone());
        let (a, b) = tokio::join!(
            svc.register_first_admin("first", "password", None),
            svc.register_first_admin("second", "password", None)
        );
        let (winner, loser) = if a.is_ok() { (a, b) } else { (b, a) };
        assert!(winner.unwrap().is_admin);
        assert!(matches!(
            loser,
            Err(ServiceError::Repository(ModelError::RegistrationClosed))
        ));
        assert_eq!(user::count(&db.pool).await.unwrap(), 1);
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM profiles")
                .fetch_one(&db.pool)
                .await
                .unwrap(),
            1
        );
    }

    #[tokio::test]
    async fn failed_profile_insert_keeps_registration_open() {
        let db = test_support::test_db().await;
        let svc = UserService::new(db.pool.clone()).with_write_actor(db.handle.clone());
        sqlx::query("CREATE TRIGGER reject_profile BEFORE INSERT ON profiles BEGIN SELECT RAISE(ABORT, 'test failure'); END").execute(&db.pool).await.unwrap();
        assert!(
            svc.register_first_admin("first", "password", None)
                .await
                .is_err()
        );
        assert!(svc.registration_open().await.unwrap());
        sqlx::query("DROP TRIGGER reject_profile")
            .execute(&db.pool)
            .await
            .unwrap();
        assert!(
            svc.register_first_admin("first", "password", None)
                .await
                .unwrap()
                .is_admin
        );
    }

    #[tokio::test]
    async fn first_run_registration_rejected_after_first_admin_exists() {
        let db = test_support::test_db().await;
        let svc = UserService::new(db.pool.clone()).with_write_actor(db.handle.clone());

        svc.register_first_admin("admin", "secret123", None)
            .await
            .expect("first admin");

        let err = svc
            .register_first_admin("admin2", "secret456", None)
            .await
            .expect_err("second registration should be rejected");

        assert!(
            matches!(
                err,
                ServiceError::Repository(ModelError::RegistrationClosed)
            ),
            "expected RegistrationClosed, got {err:?}"
        );
    }

    #[tokio::test]
    async fn correct_credentials_verify_successfully() {
        let db = test_support::test_db().await;
        let svc = UserService::new(db.pool.clone()).with_write_actor(db.handle.clone());

        let created = svc
            .register_first_admin("admin", "hunter22", None)
            .await
            .expect("register");

        let verified = svc
            .verify_credentials("admin", "hunter22")
            .await
            .expect("verify credentials");
        assert_eq!(verified.id, created.id);
    }

    #[tokio::test]
    async fn incorrect_password_returns_invalid_credentials() {
        let db = test_support::test_db().await;
        let svc = UserService::new(db.pool.clone()).with_write_actor(db.handle.clone());

        svc.register_first_admin("admin", "correct1", None)
            .await
            .expect("register");

        let err = svc
            .verify_credentials("admin", "wrong")
            .await
            .expect_err("wrong password should fail");
        assert!(
            matches!(
                err,
                ServiceError::Repository(ModelError::InvalidCredentials)
            ),
            "expected InvalidCredentials, got {err:?}"
        );
    }

    #[tokio::test]
    async fn nonexistent_username_returns_same_error_as_wrong_password() {
        let db = test_support::test_db().await;
        let svc = UserService::new(db.pool.clone()).with_write_actor(db.handle.clone());

        svc.register_first_admin("admin", "correct1", None)
            .await
            .expect("register");

        let err = svc
            .verify_credentials("nobody", "any")
            .await
            .expect_err("nonexistent user should fail");
        // The same error as a wrong password — no username enumeration.
        assert!(
            matches!(
                err,
                ServiceError::Repository(ModelError::InvalidCredentials)
            ),
            "nonexistent username should return InvalidCredentials, got {err:?}"
        );
    }

    #[tokio::test]
    async fn create_standard_user_succeeds() {
        let db = test_support::test_db().await;
        let svc = UserService::new(db.pool.clone()).with_write_actor(db.handle.clone());

        // create_user does not check the count, but seed an admin to mirror the
        // handler's admin-role precondition.
        svc.register_first_admin("admin", "password", None)
            .await
            .expect("register admin");

        let user = svc
            .create_user("bob", "bobpass1", Some("Bob"), false)
            .await
            .expect("create user");

        assert_eq!(user.username, "bob");
        assert!(!user.is_admin, "standard user should not be admin");
    }

    #[tokio::test]
    async fn create_user_creates_exactly_one_profile() {
        let db = test_support::test_db().await;
        let svc = UserService::new(db.pool.clone()).with_write_actor(db.handle.clone());

        svc.register_first_admin("admin", "password", None)
            .await
            .expect("register admin");

        let user = svc
            .create_user("bob", "bobpass1", Some("Bob"), false)
            .await
            .expect("create user");

        let profile = mariner_db::models::profile::find_by_user_id(&db.pool, user.id.clone())
            .await
            .expect("account creation must create its profile");
        assert_eq!(profile.kind, crate::profile::ProfileKind::Standard);
        assert_eq!(profile.display_name, "Bob");
        assert_eq!(profile.user_id, user.id);

        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM profiles WHERE user_id = ?1")
            .bind(user.id.to_string())
            .fetch_one(&db.pool)
            .await
            .expect("count profiles");
        assert_eq!(count, 1, "an account has exactly one profile");
    }

    #[tokio::test]
    async fn change_password_requires_current_and_rehashes() {
        let db = test_support::test_db().await;
        let svc = UserService::new(db.pool.clone()).with_write_actor(db.handle.clone());
        let user = svc
            .register_first_admin("admin", "password", None)
            .await
            .expect("register admin");

        let err = svc
            .change_password(user.id.clone(), "wrong", "newpass12")
            .await
            .expect_err("wrong current password must fail");
        assert!(
            matches!(
                err,
                ServiceError::Repository(ModelError::InvalidCredentials)
            ),
            "got {err:?}"
        );

        let err = svc
            .change_password(user.id.clone(), "password", "short")
            .await
            .expect_err("short new password must fail");
        assert!(
            matches!(
                err,
                ServiceError::Repository(ModelError::InvalidFieldValue { .. })
            ),
            "got {err:?}"
        );

        svc.change_password(user.id, "password", "newpass12")
            .await
            .expect("change password");
        assert!(svc.verify_credentials("admin", "newpass12").await.is_ok());
        assert!(svc.verify_credentials("admin", "password").await.is_err());
    }

    /// Argon2 runs on the blocking pool, so on a single async worker four
    /// concurrent verifications must still beat four sequential ones.
    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn argon2_offload_overlaps_on_one_worker() {
        let db = test_support::test_db().await;
        let svc = std::sync::Arc::new(
            UserService::new(db.pool.clone()).with_write_actor(db.handle.clone()),
        );
        svc.register_first_admin("admin", "password", None)
            .await
            .expect("register admin");

        let sequential_start = std::time::Instant::now();
        for _ in 0..4 {
            svc.verify_credentials("admin", "password")
                .await
                .expect("verify");
        }
        let sequential = sequential_start.elapsed();

        let concurrent_start = std::time::Instant::now();
        let mut handles = Vec::new();
        for _ in 0..4 {
            let svc = svc.clone();
            handles.push(tokio::spawn(async move {
                svc.verify_credentials("admin", "password").await
            }));
        }
        for handle in handles {
            assert!(handle.await.expect("task joins").is_ok());
        }
        let concurrent = concurrent_start.elapsed();

        assert!(
            concurrent < sequential,
            "argon2 is not off the async runtime: concurrent {concurrent:?} >= sequential {sequential:?}"
        );
    }

    #[tokio::test]
    async fn duplicate_username_rejected() {
        let db = test_support::test_db().await;
        let svc = UserService::new(db.pool.clone()).with_write_actor(db.handle.clone());

        svc.register_first_admin("admin", "password", None)
            .await
            .expect("register");

        svc.create_user("dup", "pass1234", None, false)
            .await
            .expect("first create");

        let err = svc
            .create_user("dup", "pass5678", None, false)
            .await
            .expect_err("duplicate username should fail");
        assert!(
            matches!(&err, ServiceError::Repository(ModelError::DuplicateUser(name)) if name == "dup"),
            "expected DuplicateUser, got {err:?}"
        );
    }

    #[tokio::test]
    async fn grant_and_list_libraries() {
        let db = test_support::test_db().await;
        let svc = UserService::new(db.pool.clone()).with_write_actor(db.handle.clone());

        let user = svc
            .register_first_admin("admin", "password", None)
            .await
            .expect("register");

        let lib = test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;

        svc.grant_library(user.id.clone(), lib.id.clone())
            .await
            .expect("grant library");

        let libs = svc.user_libraries(user.id).await.expect("list libraries");
        assert_eq!(libs, vec![lib.id]);
    }

    #[tokio::test]
    async fn revoke_library_removes_access() {
        let db = test_support::test_db().await;
        let svc = UserService::new(db.pool.clone()).with_write_actor(db.handle.clone());

        let user = svc
            .register_first_admin("admin", "password", None)
            .await
            .expect("register");

        let lib = test_support::seed_library(&db.handle, "TV", LibraryType::Tv, "").await;

        svc.grant_library(user.id.clone(), lib.id.clone())
            .await
            .expect("grant");

        svc.revoke_library(user.id.clone(), lib.id.clone())
            .await
            .expect("revoke");

        let libs = svc.user_libraries(user.id).await.expect("list");
        assert!(libs.is_empty(), "library access should be revoked");
    }

    #[tokio::test]
    async fn delete_user_cascades_cleanly() {
        let db = test_support::test_db().await;
        let svc = UserService::new(db.pool.clone()).with_write_actor(db.handle.clone());

        // create_user skips the admin check (the handler's job); call it directly here.
        let user = svc
            .create_user("temp", "password", None, false)
            .await
            .expect("create user");

        svc.delete_user(user.id.clone()).await.expect("delete user");

        let err = svc
            .find_by_id(user.id)
            .await
            .expect_err("user should be gone");
        assert!(matches!(
            err,
            ServiceError::Repository(ModelError::UserNotFound(_))
        ));
    }

    #[tokio::test]
    async fn delete_last_admin_is_refused() {
        let db = test_support::test_db().await;
        let svc = UserService::new(db.pool.clone()).with_write_actor(db.handle.clone());

        let admin = svc
            .register_first_admin("admin", "password", None)
            .await
            .expect("first admin");

        let err = svc
            .delete_user(admin.id)
            .await
            .expect_err("last admin must not be deletable");
        assert!(
            matches!(
                err,
                ServiceError::Repository(ModelError::LastAdminLocked(_))
            ),
            "expected LastAdminLocked, got {err:?}"
        );
    }

    #[tokio::test]
    async fn demote_last_admin_is_refused() {
        let db = test_support::test_db().await;
        let svc = UserService::new(db.pool.clone()).with_write_actor(db.handle.clone());

        let admin = svc
            .register_first_admin("admin", "password", None)
            .await
            .expect("first admin");

        let err = svc
            .update_user(admin.id, None, false, None, None)
            .await
            .expect_err("last admin must not be demoted");
        assert!(
            matches!(
                err,
                ServiceError::Repository(ModelError::LastAdminLocked(_))
            ),
            "expected LastAdminLocked, got {err:?}"
        );
    }

    #[tokio::test]
    async fn deleting_an_admin_works_when_another_admin_exists() {
        let db = test_support::test_db().await;
        let svc = UserService::new(db.pool.clone()).with_write_actor(db.handle.clone());

        let admin = svc
            .register_first_admin("admin", "password", None)
            .await
            .expect("first admin");
        let second = svc
            .create_user("second", "password", None, true)
            .await
            .expect("second admin");

        svc.delete_user(admin.id.clone())
            .await
            .expect("delete one admin");
        assert!(svc.find_by_id(admin.id).await.is_err());
        assert!(svc.find_by_id(second.id).await.is_ok());
    }

    #[tokio::test]
    async fn demoting_an_admin_works_when_another_admin_exists() {
        let db = test_support::test_db().await;
        let svc = UserService::new(db.pool.clone()).with_write_actor(db.handle.clone());

        let admin = svc
            .register_first_admin("admin", "password", None)
            .await
            .expect("first admin");
        svc.create_user("second", "password", None, true)
            .await
            .expect("second admin");

        let demoted = svc
            .update_user(admin.id, None, false, None, None)
            .await
            .expect("demote is allowed with a second admin");
        assert!(!demoted.is_admin);
    }

    #[tokio::test]
    async fn update_user_sets_restriction_and_pin() {
        let db = test_support::test_db().await;
        let svc = UserService::new(db.pool.clone()).with_write_actor(db.handle.clone());

        svc.register_first_admin("admin", "password", None)
            .await
            .expect("register");
        let user = svc
            .create_user("kid", "kidpass1", None, false)
            .await
            .expect("create kid");

        let updated = svc
            .update_user(user.id.clone(), None, false, Some("PG-13"), Some("1234"))
            .await
            .expect("update should succeed");

        assert!(
            updated.pin_hash.is_some(),
            "pin should be stored as a hash, not cleartext"
        );
        assert_ne!(
            updated.pin_hash.as_deref(),
            Some("1234"),
            "pin must never be stored in cleartext"
        );

        // The ceiling lives on the profile.
        let profile = mariner_db::models::profile::find_by_user_id(&db.pool, user.id.clone())
            .await
            .expect("profile");
        assert_eq!(profile.max_content_rating.as_deref(), Some("PG-13"));

        let fetched = svc.find_by_id(user.id).await.expect("fetch");
        assert_eq!(fetched.pin_hash, updated.pin_hash);
    }

    #[tokio::test]
    async fn update_user_clears_restriction_and_pin() {
        let db = test_support::test_db().await;
        let svc = UserService::new(db.pool.clone()).with_write_actor(db.handle.clone());

        svc.register_first_admin("admin", "password", None)
            .await
            .expect("register");
        let user = svc
            .create_user("kid", "kidpass1", None, false)
            .await
            .expect("create kid");

        svc.update_user(user.id.clone(), None, false, Some("PG"), Some("1234"))
            .await
            .expect("set restriction");

        let cleared = svc
            .update_user(user.id.clone(), None, false, None, None)
            .await
            .expect("clear restriction");
        assert_eq!(cleared.pin_hash, None);
        let profile = mariner_db::models::profile::find_by_user_id(&db.pool, user.id)
            .await
            .expect("profile");
        assert_eq!(profile.max_content_rating, None);
    }

    #[tokio::test]
    async fn update_user_rejects_unknown_max_rating() {
        let db = test_support::test_db().await;
        let svc = UserService::new(db.pool.clone()).with_write_actor(db.handle.clone());

        svc.register_first_admin("admin", "password", None)
            .await
            .expect("register");
        let user = svc
            .create_user("kid", "kidpass1", None, false)
            .await
            .expect("create kid");

        let err = svc
            .update_user(user.id, None, false, Some("FSK 16"), None)
            .await
            .expect_err("unknown rating should be rejected");
        assert!(
            matches!(
                &err,
                ServiceError::Repository(ModelError::InvalidFieldValue {
                    field_name,
                    ..
                }) if field_name == "max_content_rating"
            ),
            "expected InvalidFieldValue on max_content_rating, got {err:?}"
        );
    }

    #[tokio::test]
    async fn update_user_rejects_invalid_pin() {
        let db = test_support::test_db().await;
        let svc = UserService::new(db.pool.clone()).with_write_actor(db.handle.clone());

        svc.register_first_admin("admin", "password", None)
            .await
            .expect("register");
        let user = svc
            .create_user("kid", "kidpass1", None, false)
            .await
            .expect("create kid");

        for bad in ["123", "123456789", "12ab", ""] {
            let err = svc
                .update_user(user.id.clone(), None, false, None, Some(bad))
                .await
                .expect_err("invalid pin should be rejected");
            assert!(
                matches!(
                    &err,
                    ServiceError::Repository(ModelError::InvalidFieldValue { field_name, .. })
                        if field_name == "pin"
                ),
                "expected InvalidFieldValue on pin for {bad:?}, got {err:?}"
            );
        }
    }

    #[tokio::test]
    async fn update_user_nonexistent_returns_not_found() {
        let db = test_support::test_db().await;
        let svc = UserService::new(db.pool.clone()).with_write_actor(db.handle.clone());

        let err = svc
            .update_user(UserId::new(), None, false, None, None)
            .await
            .expect_err("should fail");
        assert!(matches!(
            err,
            ServiceError::Repository(ModelError::UserNotFound(_))
        ));
    }

    #[tokio::test]
    async fn verify_pin_accepts_correct_pin() {
        let db = test_support::test_db().await;
        let svc = UserService::new(db.pool.clone()).with_write_actor(db.handle.clone());

        svc.register_first_admin("admin", "password", None)
            .await
            .expect("register");
        let user = svc
            .create_user("kid", "kidpass1", None, false)
            .await
            .expect("create kid");
        svc.update_user(user.id.clone(), None, false, Some("PG"), Some("4321"))
            .await
            .expect("set pin");
        let fetched = svc.find_by_id(user.id).await.expect("fetch");

        assert_eq!(
            svc.verify_pin(&fetched, "4321").await.expect("verify"),
            PinCheck::Valid
        );
        assert_eq!(
            svc.verify_pin(&fetched, "9999").await.expect("verify"),
            PinCheck::Invalid
        );
    }

    #[tokio::test]
    async fn verify_pin_without_configured_pin_returns_invalid() {
        let db = test_support::test_db().await;
        let svc = UserService::new(db.pool.clone()).with_write_actor(db.handle.clone());

        svc.register_first_admin("admin", "password", None)
            .await
            .expect("register");
        let user = svc
            .create_user("kid", "kidpass1", None, false)
            .await
            .expect("create kid");

        assert_eq!(
            svc.verify_pin(&user, "1234").await.expect("verify"),
            PinCheck::Invalid
        );
    }

    #[tokio::test]
    async fn repeated_wrong_pins_lock_the_override() {
        let db = test_support::test_db().await;
        let svc = UserService::with_pin_lockout_seconds(db.pool.clone(), 3600)
            .with_write_actor(db.handle.clone());

        svc.register_first_admin("admin", "password", None)
            .await
            .expect("register");
        let user = svc
            .create_user("kid", "kidpass1", None, false)
            .await
            .expect("create kid");
        svc.update_user(user.id.clone(), None, false, Some("PG"), Some("1234"))
            .await
            .expect("set pin");
        let fetched = svc.find_by_id(user.id).await.expect("fetch");

        for _ in 0..MAX_PIN_ATTEMPTS - 1 {
            assert_eq!(
                svc.verify_pin(&fetched, "0000").await.expect("wrong pin"),
                PinCheck::Invalid
            );
        }

        let locked = svc.verify_pin(&fetched, "0000").await.expect("lock");
        assert!(
            matches!(locked, PinCheck::Locked { retry_after_seconds } if retry_after_seconds == 3600),
            "expected Locked with the configured window, got {locked:?}"
        );

        assert!(
            matches!(
                svc.verify_pin(&fetched, "1234")
                    .await
                    .expect("while locked"),
                PinCheck::Locked { .. }
            ),
            "correct PIN must not work while the override is locked"
        );
    }

    #[tokio::test]
    async fn successful_pin_resets_the_failure_counter() {
        let db = test_support::test_db().await;
        let svc = UserService::new(db.pool.clone()).with_write_actor(db.handle.clone());

        svc.register_first_admin("admin", "password", None)
            .await
            .expect("register");
        let user = svc
            .create_user("kid", "kidpass1", None, false)
            .await
            .expect("create kid");
        svc.update_user(user.id.clone(), None, false, Some("PG"), Some("1234"))
            .await
            .expect("set pin");
        let fetched = svc.find_by_id(user.id.clone()).await.expect("fetch");

        assert_eq!(
            svc.verify_pin(&fetched, "0000").await.expect("wrong"),
            PinCheck::Invalid
        );
        assert_eq!(
            svc.verify_pin(&fetched, "0000").await.expect("wrong"),
            PinCheck::Invalid
        );
        assert_eq!(
            svc.verify_pin(&fetched, "1234").await.expect("correct"),
            PinCheck::Valid
        );

        let fresh = svc.find_by_id(user.id).await.expect("fetch");
        assert_eq!(
            fresh.pin_failed_attempts, 0,
            "counter must reset on success"
        );
        assert_eq!(fresh.pin_locked_until, None);
    }

    #[tokio::test]
    async fn pin_lock_expires_after_the_window() {
        let db = test_support::test_db().await;
        // 2 s, not 1: `now_secs` truncates, so lock-set and the "still locked"
        // assertion can land on different whole-second boundaries.
        let svc = UserService::with_pin_lockout_seconds(db.pool.clone(), 2)
            .with_write_actor(db.handle.clone());

        svc.register_first_admin("admin", "password", None)
            .await
            .expect("register");
        let user = svc
            .create_user("kid", "kidpass1", None, false)
            .await
            .expect("create kid");
        svc.update_user(user.id.clone(), None, false, Some("PG"), Some("1234"))
            .await
            .expect("set pin");
        let fetched = svc.find_by_id(user.id).await.expect("fetch");

        for _ in 0..MAX_PIN_ATTEMPTS {
            let _ = svc.verify_pin(&fetched, "0000").await.expect("wrong");
        }
        assert!(
            matches!(
                svc.verify_pin(&fetched, "1234").await.expect("locked"),
                PinCheck::Locked { .. }
            ),
            "PIN should be locked right after the threshold"
        );

        tokio::time::sleep(std::time::Duration::from_millis(2100)).await;
        assert_eq!(
            svc.verify_pin(&fetched, "1234")
                .await
                .expect("after expiry"),
            PinCheck::Valid,
            "an expired lock must be cleared and allow entry again"
        );
    }
}
