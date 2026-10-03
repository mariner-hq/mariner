//! Profile service — the viewer persona, its avatar, and its preferences.

use crate::domain::{ProfileId, UserId};
use crate::models::error::ModelError;
use crate::models::{profile, profile_preference};
use crate::preferences::{
    default_value, find_preference_def, validate_preference, PreferenceDef, PreferenceError,
    PreferenceSource, PROFILE_PREFERENCES,
};
use crate::profile::{validate_avatar_key, ProfileKind};
use crate::services::ServiceError;
use crate::write_actor::WriteActorHandle;
use serde_json::Value;
use sqlx::SqlitePool;
use std::collections::HashMap;

/// A preference's effective value, its definition, and where the value came from.
#[derive(Debug, Clone, PartialEq)]
pub struct PreferenceValue {
    pub def: &'static PreferenceDef,
    pub value: Value,
    pub source: PreferenceSource,
}

/// The result of setting or resetting a preference.
#[derive(Debug, Clone, PartialEq)]
pub struct PreferenceApplied {
    pub key: String,
    pub value: Value,
    pub source: PreferenceSource,
}

/// Manages viewer profiles and their preferences.
#[derive(Debug, Clone)]
pub struct ProfileService {
    pool: SqlitePool,
    write_actor: Option<WriteActorHandle>,
}

impl ProfileService {
    /// Create a profile service backed by the given pool.
    pub fn new(pool: SqlitePool) -> Self {
        Self {
            pool,
            write_actor: None,
        }
    }

    /// Attach a WriteActor handle. Called from `main.rs`.
    pub fn with_write_actor(mut self, handle: WriteActorHandle) -> Self {
        self.write_actor = Some(handle);
        self
    }

    fn wa(&self) -> Result<&WriteActorHandle, ServiceError> {
        self.write_actor
            .as_ref()
            .ok_or(ServiceError::WriteActorNotConfigured)
    }

    /// The profile owned by an account.
    pub async fn find_for_user(&self, user_id: UserId) -> Result<profile::Profile, ServiceError> {
        Ok(profile::find_by_user_id(&self.pool, user_id).await?)
    }

    /// Every profile (admin listings).
    pub async fn all(&self) -> Result<Vec<profile::Profile>, ServiceError> {
        Ok(profile::find_all(&self.pool).await?)
    }

    /// A profile by id, scoped to its owner.
    pub async fn find_by_id_for_user(
        &self,
        id: ProfileId,
        user_id: UserId,
    ) -> Result<profile::Profile, ServiceError> {
        Ok(profile::find_by_id_for_user(&self.pool, id, user_id).await?)
    }

    /// Ensure an account has its profile, creating a standard one if missing.
    ///
    /// Accounts are normally born with a profile through the atomic
    /// account-creation path; this is the repair path for a profile-less row.
    pub async fn ensure_default_for_user(
        &self,
        user_id: UserId,
        display_name: &str,
    ) -> Result<profile::Profile, ServiceError> {
        match profile::find_by_user_id(&self.pool, user_id.clone()).await {
            Ok(existing) => Ok(existing),
            Err(ModelError::ProfileNotFound(_)) => {
                let now = crate::util::now_secs()?;
                Ok(profile::insert(
                    self.wa()?,
                    &profile::NewProfile {
                        user_id,
                        display_name: display_name.to_owned(),
                        kind: ProfileKind::Standard,
                        avatar_key: None,
                        max_content_rating: None,
                        created_at: now,
                        updated_at: now,
                    },
                )
                .await?)
            }
            Err(e) => Err(e.into()),
        }
    }

    /// Update the owner-writable fields of a profile.
    pub async fn update_own_profile(
        &self,
        profile_id: ProfileId,
        user_id: UserId,
        display_name: &str,
        avatar_key: Option<&str>,
    ) -> Result<profile::Profile, ServiceError> {
        if let Some(key) = avatar_key {
            validate_avatar_key(key)?;
        }
        // Ownership check: a foreign profile id is a not-found, not a forbidden.
        profile::find_by_id_for_user(&self.pool, profile_id.clone(), user_id).await?;

        Ok(profile::update(
            &self.pool,
            self.wa()?,
            profile_id,
            &profile::UpdateProfile {
                display_name: display_name.to_owned(),
                avatar_key: avatar_key.map(str::to_owned),
            },
        )
        .await?)
    }

    /// Full-replace the admin-controlled fields of a profile.
    pub async fn update_admin(
        &self,
        profile_id: ProfileId,
        display_name: &str,
        kind: ProfileKind,
        avatar_key: Option<&str>,
        max_content_rating: Option<&str>,
    ) -> Result<profile::Profile, ServiceError> {
        if let Some(key) = avatar_key {
            validate_avatar_key(key)?;
        }
        let max_content_rating = match max_content_rating {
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

        Ok(profile::update_admin(
            &self.pool,
            self.wa()?,
            profile_id,
            &profile::UpdateAdminProfile {
                display_name: display_name.to_owned(),
                kind,
                avatar_key: avatar_key.map(str::to_owned),
                max_content_rating,
            },
        )
        .await?)
    }

    /// Every registered preference with its effective value and source.
    pub async fn preferences(
        &self,
        profile_id: ProfileId,
    ) -> Result<Vec<PreferenceValue>, ServiceError> {
        let stored = profile_preference::find_all_for_profile(&self.pool, profile_id).await?;
        let by_key: HashMap<String, String> =
            stored.into_iter().map(|p| (p.key, p.value)).collect();

        Ok(PROFILE_PREFERENCES
            .iter()
            .map(|def| {
                let stored_value = by_key
                    .get(def.key)
                    .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
                    .filter(|value| validate_preference(def, value).is_ok());
                match stored_value {
                    Some(value) => PreferenceValue {
                        def,
                        value,
                        source: PreferenceSource::Profile,
                    },
                    None => PreferenceValue {
                        def,
                        value: default_value(def),
                        source: PreferenceSource::Default,
                    },
                }
            })
            .collect())
    }

    /// Persist a preference, validating it against its registry definition.
    pub async fn set_preference(
        &self,
        profile_id: ProfileId,
        key: &str,
        value: Value,
    ) -> Result<PreferenceApplied, ServiceError> {
        let def =
            find_preference_def(key).ok_or_else(|| PreferenceError::UnknownKey(key.to_owned()))?;
        validate_preference(def, &value)?;

        let encoded = serde_json::to_string(&value)
            .map_err(|e| ModelError::DatabaseError(format!("failed to encode preference: {e}")))?;
        let now = crate::util::now_secs()?;
        profile_preference::upsert(self.wa()?, profile_id, key, &encoded, now).await?;

        Ok(PreferenceApplied {
            key: key.to_owned(),
            value,
            source: PreferenceSource::Profile,
        })
    }

    /// Remove a preference, restoring its registry default. Idempotent.
    pub async fn reset_preference(
        &self,
        profile_id: ProfileId,
        key: &str,
    ) -> Result<PreferenceApplied, ServiceError> {
        let def =
            find_preference_def(key).ok_or_else(|| PreferenceError::UnknownKey(key.to_owned()))?;
        profile_preference::delete(self.wa()?, profile_id, key).await?;

        Ok(PreferenceApplied {
            key: key.to_owned(),
            value: default_value(def),
            source: PreferenceSource::Default,
        })
    }
}
