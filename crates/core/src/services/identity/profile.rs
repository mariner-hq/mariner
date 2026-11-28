//! Profile service — the viewer persona, its avatar, and its preferences.

use crate::preferences::{
    default_value, find_preference_def, validate_preference, PreferenceDef, PreferenceError,
    PreferenceSource, PROFILE_PREFERENCES,
};
use crate::profile::{validate_avatar_key, ProfileKind};
use crate::services::ServiceError;
use crate::{ProfileId, UserId};
use mariner_db::models::error::ModelError;
use mariner_db::models::{profile, profile_preference};
use mariner_db::write_actor::WriteActorHandle;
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
                        theme_id: None,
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
        crate::profile::validate_display_name(display_name)?;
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

    /// Set or clear the caller's per-user theme override.
    pub async fn set_theme(
        &self,
        profile_id: ProfileId,
        user_id: UserId,
        theme_id: Option<&str>,
    ) -> Result<profile::Profile, ServiceError> {
        // Ownership check first: a foreign profile id is not found, not forbidden.
        profile::find_by_id_for_user(&self.pool, profile_id.clone(), user_id).await?;
        Ok(profile::update_theme(&self.pool, self.wa()?, profile_id, theme_id).await?)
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
        crate::profile::validate_display_name(display_name)?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::ProfileError;
    use crate::test_support;
    use mariner_db::models::error::ModelError;
    use serde_json::json;

    async fn service() -> (test_support::TestDb, ProfileService) {
        let db = test_support::test_db().await;
        let svc = ProfileService::new(db.pool.clone()).with_write_actor(db.handle.clone());
        (db, svc)
    }

    #[tokio::test]
    async fn ensure_default_is_a_no_op_when_the_profile_exists() {
        let (db, svc) = service().await;
        let user = test_support::seed_user(&db.handle, "owner", false).await;
        let seeded = svc.find_for_user(user.id.clone()).await.expect("profile");

        let ensured = svc
            .ensure_default_for_user(user.id.clone(), "Ignored")
            .await
            .expect("ensure");
        assert_eq!(ensured.id, seeded.id, "must return the existing profile");
        assert_eq!(ensured.display_name, "owner");
    }

    #[tokio::test]
    async fn ensure_default_repairs_a_profile_less_account() {
        let (db, svc) = service().await;
        let user = test_support::seed_user(&db.handle, "orphan", false).await;

        // Simulate the repair path: an account that lost its profile.
        db.handle
            .delete(
                mariner_db::write_actor::WritePriority::High,
                mariner_db::write_actor::TableName::Profiles,
                vec!["user_id"],
                vec![mariner_db::write_actor::SqlValue::text(user.id.to_string())],
            )
            .await
            .expect("delete profile");

        let repaired = svc
            .ensure_default_for_user(user.id.clone(), "Repaired")
            .await
            .expect("repair");
        assert_eq!(repaired.kind, ProfileKind::Standard);
        assert_eq!(repaired.display_name, "Repaired");
        assert_eq!(repaired.max_content_rating, None);

        // A second repair is a no-op — the row is not duplicated.
        let again = svc
            .ensure_default_for_user(user.id.clone(), "Elsewhere")
            .await
            .expect("repair again");
        assert_eq!(again.id, repaired.id);
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM profiles WHERE user_id = ?1")
            .bind(user.id.to_string())
            .fetch_one(&db.pool)
            .await
            .expect("count");
        assert_eq!(count, 1);
    }

    #[tokio::test]
    async fn update_own_profile_persists_and_validates_avatar() {
        let (db, svc) = service().await;
        let user = test_support::seed_user(&db.handle, "owner", false).await;
        let profile = svc.find_for_user(user.id.clone()).await.expect("profile");

        let updated = svc
            .update_own_profile(profile.id.clone(), user.id.clone(), "Renamed", Some("12-1"))
            .await
            .expect("update");
        assert_eq!(updated.display_name, "Renamed");
        assert_eq!(updated.avatar_key.as_deref(), Some("12-1"));
        assert_eq!(updated.kind, ProfileKind::Standard, "owner cannot set kind");

        let err = svc
            .update_own_profile(profile.id.clone(), user.id.clone(), "Bad", Some("../etc"))
            .await
            .expect_err("avatar key must be rejected");
        assert!(
            matches!(
                err,
                ServiceError::Profile(ProfileError::InvalidAvatarKey(_))
            ),
            "got {err:?}"
        );
    }

    #[tokio::test]
    async fn update_own_profile_rejects_a_foreign_profile() {
        let (db, svc) = service().await;
        let owner = test_support::seed_user(&db.handle, "owner", false).await;
        let other = test_support::seed_user(&db.handle, "other", false).await;
        let profile = svc.find_for_user(owner.id).await.expect("profile");

        let err = svc
            .update_own_profile(profile.id, other.id, "Hijack", None)
            .await
            .expect_err("foreign profile must be a not-found");
        assert!(
            matches!(
                err,
                ServiceError::Repository(ModelError::ProfileNotFound(_))
            ),
            "got {err:?}"
        );
    }

    #[tokio::test]
    async fn update_admin_sets_kind_and_ceiling() {
        let (db, svc) = service().await;
        let user = test_support::seed_user(&db.handle, "owner", false).await;
        let profile = svc.find_for_user(user.id).await.expect("profile");

        let updated = svc
            .update_admin(
                profile.id.clone(),
                "Kiddo",
                ProfileKind::Kid,
                Some("7"),
                Some("PG-13"),
            )
            .await
            .expect("admin update");
        assert_eq!(updated.kind, ProfileKind::Kid);
        assert_eq!(updated.avatar_key.as_deref(), Some("7"));
        assert_eq!(updated.max_content_rating.as_deref(), Some("PG-13"));

        let err = svc
            .update_admin(
                profile.id.clone(),
                "Kiddo",
                ProfileKind::Kid,
                None,
                Some("XYZ"),
            )
            .await
            .expect_err("unknown rating must be rejected");
        assert!(
            matches!(
                err,
                ServiceError::Repository(ModelError::InvalidFieldValue { .. })
            ),
            "got {err:?}"
        );

        let err = svc
            .update_admin(profile.id, "Kiddo", ProfileKind::Kid, Some("nope"), None)
            .await
            .expect_err("bad avatar must be rejected");
        assert!(
            matches!(
                err,
                ServiceError::Profile(ProfileError::InvalidAvatarKey(_))
            ),
            "got {err:?}"
        );
    }

    #[tokio::test]
    async fn preferences_start_at_defaults() {
        let (db, svc) = service().await;
        let user = test_support::seed_user(&db.handle, "owner", false).await;
        let profile = svc.find_for_user(user.id).await.expect("profile");

        let prefs = svc.preferences(profile.id).await.expect("preferences");
        assert_eq!(prefs.len(), PROFILE_PREFERENCES.len());
        for pref in prefs {
            assert_eq!(pref.source, PreferenceSource::Default);
            assert_eq!(pref.value, default_value(pref.def));
        }
    }

    #[tokio::test]
    async fn hidden_tour_preference_defaults_and_persists() {
        let (db, svc) = service().await;
        let user = test_support::seed_user(&db.handle, "owner", false).await;
        let profile = svc.find_for_user(user.id).await.expect("profile");

        // Ships off on every account, and is still returned by the service so
        // the client can read it (the UI layer hides it from settings).
        let before = svc
            .preferences(profile.id.clone())
            .await
            .expect("preferences")
            .into_iter()
            .find(|p| p.def.key == "onboarding.tour_completed")
            .expect("registered key");
        assert!(before.def.hidden);
        assert_eq!(before.value, json!(false));
        assert_eq!(before.source, PreferenceSource::Default);

        svc.set_preference(profile.id.clone(), "onboarding.tour_completed", json!(true))
            .await
            .expect("set");

        let after = svc
            .preferences(profile.id.clone())
            .await
            .expect("preferences")
            .into_iter()
            .find(|p| p.def.key == "onboarding.tour_completed")
            .expect("registered key");
        assert_eq!(after.value, json!(true));
        assert_eq!(after.source, PreferenceSource::Profile);
    }

    #[tokio::test]
    async fn set_then_reset_preference_round_trips() {
        let (db, svc) = service().await;
        let user = test_support::seed_user(&db.handle, "owner", false).await;
        let profile = svc.find_for_user(user.id).await.expect("profile");

        let applied = svc
            .set_preference(profile.id.clone(), "playback.default_volume", json!(33))
            .await
            .expect("set");
        assert_eq!(applied.value, json!(33));
        assert_eq!(applied.source, PreferenceSource::Profile);

        let stored = svc
            .preferences(profile.id.clone())
            .await
            .expect("preferences")
            .into_iter()
            .find(|p| p.def.key == "playback.default_volume")
            .expect("registered key");
        assert_eq!(stored.value, json!(33));
        assert_eq!(stored.source, PreferenceSource::Profile);

        let reset = svc
            .reset_preference(profile.id.clone(), "playback.default_volume")
            .await
            .expect("reset");
        assert_eq!(reset.value, json!(70));
        assert_eq!(reset.source, PreferenceSource::Default);

        // Resetting an already-default preference is idempotent.
        let again = svc
            .reset_preference(profile.id, "playback.default_volume")
            .await
            .expect("reset again");
        assert_eq!(again.value, json!(70));
    }

    #[tokio::test]
    async fn preference_validation_rejects_bad_input() {
        let (db, svc) = service().await;
        let user = test_support::seed_user(&db.handle, "owner", false).await;
        let profile = svc.find_for_user(user.id).await.expect("profile");

        let cases = [
            ("nope.key", json!(true)),
            ("playback.autoplay_next", json!("yes")),
            ("playback.default_volume", json!(101)),
            ("subtitles.preferred_language", json!("EN")),
            ("playback.resume_behaviour", json!("nope")),
        ];
        for (key, value) in cases {
            let err = svc
                .set_preference(profile.id.clone(), key, value)
                .await
                .expect_err("value must be rejected");
            assert!(
                matches!(err, ServiceError::Preference(_)),
                "{key}: got {err:?}"
            );
        }
    }

    #[tokio::test]
    async fn preferences_do_not_leak_between_profiles() {
        let (db, svc) = service().await;
        let alice = test_support::seed_user(&db.handle, "alice", false).await;
        let bob = test_support::seed_user(&db.handle, "bob", false).await;
        let alice_profile = svc.find_for_user(alice.id).await.expect("alice");
        let bob_profile = svc.find_for_user(bob.id).await.expect("bob");

        svc.set_preference(alice_profile.id, "playback.autoplay_next", json!(false))
            .await
            .expect("set for alice");

        let bob_pref = svc
            .preferences(bob_profile.id)
            .await
            .expect("bob preferences")
            .into_iter()
            .find(|p| p.def.key == "playback.autoplay_next")
            .expect("registered key");
        assert_eq!(bob_pref.source, PreferenceSource::Default);
        assert_eq!(bob_pref.value, json!(true));
    }
}
