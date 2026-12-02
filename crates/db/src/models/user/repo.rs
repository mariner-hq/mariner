use super::model::{NewUser, User, UserIdentity};
use crate::models::error::ModelError;
use crate::models::profile::{NewProfile, Profile};
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WriteCommand};
use crate::{ProfileId, UserId};
use mariner_types::ProfileKind;
use sqlx::SqlitePool;
use tokio::sync::oneshot;

/// Insert a new account together with its default profile.
///
/// Every account has exactly one profile, so this creates both; the profile
/// starts as `standard` with no avatar or content ceiling.
pub async fn insert(write_actor: &WriteActorHandle, new: &NewUser) -> Result<User, ModelError> {
    let display_name = new
        .display_name
        .clone()
        .unwrap_or_else(|| new.username.clone());
    let (user, _profile) =
        insert_with_profile(write_actor, new, &display_name, ProfileKind::Standard, None).await?;
    Ok(user)
}

/// Create an account and its profile in one transaction, returning both.
///
/// The pair is created together so an account can never exist without a
/// profile. `profile_display_name` is the viewer name (the caller falls back
/// to the username when the account has no display name).
pub async fn insert_with_profile(
    write_actor: &WriteActorHandle,
    new: &NewUser,
    profile_display_name: &str,
    kind: ProfileKind,
    avatar_key: Option<String>,
) -> Result<(User, Profile), ModelError> {
    let user_id = UserId::new();
    let profile_id = ProfileId::new();
    let profile = NewProfile {
        user_id: user_id.clone(),
        display_name: profile_display_name.to_owned(),
        kind,
        avatar_key,
        theme_id: None,
        max_content_rating: None,
        created_at: new.created_at,
        updated_at: new.updated_at,
    };

    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::CreateUserWithProfile {
            user: new.clone(),
            profile: profile.clone(),
            profile_id: profile_id.clone(),
            reply: tx,
        })
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    rx.await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| {
            if e.is_unique_violation() {
                ModelError::DuplicateUser(new.username.clone())
            } else {
                ModelError::DatabaseError(e.to_string())
            }
        })?;

    let user = User {
        id: user_id,
        username: new.username.clone(),
        password_hash: new.password_hash.clone(),
        display_name: new.display_name.clone(),
        is_admin: new.is_admin,
        pin_hash: None,
        pin_failed_attempts: 0,
        pin_locked_until: None,
        created_at: new.created_at,
        updated_at: new.updated_at,
    };
    let profile = Profile {
        id: profile_id,
        user_id: user.id.clone(),
        display_name: profile.display_name,
        kind,
        avatar_key: profile.avatar_key,
        theme_id: None,
        max_content_rating: None,
        created_at: new.created_at,
        updated_at: new.updated_at,
    };
    Ok((user, profile))
}

/// Find a user by username.
pub async fn find_by_username(pool: &SqlitePool, username: &str) -> Result<User, ModelError> {
    sqlx::query_as::<_, User>(
        "SELECT id, username, password_hash, display_name, is_admin, \
                    pin_hash, pin_failed_attempts, pin_locked_until, \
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
///
/// Compile-time checked against the checked-in `.sqlx` offline metadata.
pub async fn find_by_id(pool: &SqlitePool, id: UserId) -> Result<User, ModelError> {
    sqlx::query_as!(
        User,
        "SELECT id AS \"id!: UserId\", \
                username AS \"username!: String\", \
                password_hash AS \"password_hash!: String\", \
                display_name AS \"display_name?: String\", \
                is_admin AS \"is_admin!: bool\", \
                pin_hash AS \"pin_hash?: String\", \
                pin_failed_attempts AS \"pin_failed_attempts!: i64\", \
                pin_locked_until AS \"pin_locked_until?: i64\", \
                created_at AS \"created_at!: i64\", \
                updated_at AS \"updated_at!: i64\" \
         FROM users WHERE id = ?1",
        id
    )
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?
    .ok_or_else(|| ModelError::UserNotFound(id.to_string()))
}

/// Load public account identities (id, username, display name) by id.
///
/// Returns an empty `Vec` when `ids` is empty — no query is executed. Used by
/// read-only surfaces (admin diagnostics) that need the owner's name but must
/// not load credential material.
pub async fn find_identities_by_ids(
    pool: &SqlitePool,
    ids: &[UserId],
) -> Result<Vec<UserIdentity>, ModelError> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }

    let mut builder = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
        "SELECT id, username, display_name FROM users WHERE id IN (",
    );
    let mut separated = builder.separated(", ");
    for id in ids {
        separated.push_bind(id.clone());
    }
    separated.push_unseparated(")");

    builder
        .build_query_as::<UserIdentity>()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// The concrete column values for an atomic account+profile update.
#[derive(Debug, Clone)]
pub struct UpdateUserWithProfile {
    pub user_id: UserId,
    pub display_name: Option<String>,
    pub is_admin: bool,
    pub pin_hash: Option<String>,
    pub profile_id: ProfileId,
    pub profile_display_name: String,
    pub profile_kind: ProfileKind,
    pub profile_avatar_key: Option<String>,
    pub profile_max_content_rating: Option<String>,
}

/// Update an account and its profile in one atomic write: both UPDATEs run
/// inside one write-actor savepoint, so a failure in either rolls back both.
pub async fn update_with_profile(
    write_actor: &WriteActorHandle,
    params: &UpdateUserWithProfile,
) -> Result<(), ModelError> {
    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::UpdateUserWithProfile {
            user_id: params.user_id.clone(),
            display_name: params.display_name.clone(),
            is_admin: params.is_admin,
            pin_hash: params.pin_hash.clone(),
            profile_id: params.profile_id.clone(),
            profile_display_name: params.profile_display_name.clone(),
            profile_kind: params.profile_kind,
            profile_avatar_key: params.profile_avatar_key.clone(),
            profile_max_content_rating: params.profile_max_content_rating.clone(),
            reply: tx,
        })
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    rx.await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}

/// Update only a user's password hash. Used by the self-service password
/// change, which must not touch the account's other fields.
pub async fn update_password(
    write_actor: &WriteActorHandle,
    id: UserId,
    password_hash: &str,
) -> Result<(), ModelError> {
    let now = crate::util::now_secs()?;
    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::GenericUpdate {
            table: TableName::Users,
            set_columns: vec!["password_hash", "updated_at"],
            set_values: vec![SqlValue::text(password_hash), SqlValue::integer(now)],
            filter_columns: vec!["id"],
            filter_values: vec![SqlValue::text(id.to_string())],
            reply: tx,
        })
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    let rows = rx
        .await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    if rows == 0 {
        return Err(ModelError::UserNotFound(id.to_string()));
    }
    Ok(())
}

/// Count the total number of users. Used by the first-run registration check:
/// when count is zero, the first admin can be created without auth.
pub async fn count(pool: &SqlitePool) -> Result<i64, ModelError> {
    let row: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM users")
        .fetch_one(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.0)
}

/// Count admin accounts — the last-admin guard (demote/delete refused when
/// this would drop the count to zero).
pub async fn count_admins(pool: &SqlitePool) -> Result<i64, ModelError> {
    let row: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM users WHERE is_admin = 1")
        .fetch_one(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.0)
}

/// Return every user, ordered by username.
pub async fn find_all(pool: &SqlitePool) -> Result<Vec<User>, ModelError> {
    sqlx::query_as::<_, User>(
        "SELECT id, username, password_hash, display_name, is_admin, \
                    pin_hash, pin_failed_attempts, pin_locked_until, \
                    created_at, updated_at \
         FROM users ORDER BY username",
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Delete a user by id.
/// Idempotent — returns `Ok()` even if the user does not exist.
pub async fn delete(write_actor: &WriteActorHandle, id: UserId) -> Result<(), ModelError> {
    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::GenericDelete {
            table: TableName::Users,
            filter_columns: vec!["id"],
            filter_values: vec![SqlValue::text(id.to_string())],
            reply: tx,
        })
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    rx.await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}

/// Find a user by their OIDC (issuer, subject) identity.
pub async fn find_by_oidc(
    pool: &SqlitePool,
    issuer: &str,
    subject: &str,
) -> Result<User, ModelError> {
    sqlx::query_as::<_, User>(
        "SELECT id, username, password_hash, display_name, is_admin, \
                    pin_hash, pin_failed_attempts, pin_locked_until, \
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
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    rx.await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}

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
        .await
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
        .await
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
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    rx.await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}
