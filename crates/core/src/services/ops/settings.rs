//! Runtime settings management: read, apply and reset through the
//! [`ConfigStore`], persisting overrides in `app_settings` and reporting
//! provenance (`source`).

use super::provider_validation::{
    CredentialCheck, CredentialDisposition, ProviderCredential, ProviderCredentialState,
    ProviderCredentialStatus, ProviderCredentialValidator,
};
use crate::config::{
    MAX_PROVIDER_KEY_BYTES, SettingDef, SettingKind, SettingSection, validate_setting,
};
use crate::config_store::{ConfigStore, Source};
use mariner_db::models::app_setting;
use mariner_db::models::error::ModelError;
use mariner_db::write_actor::WriteActorHandle;
use serde_json::Value;
use std::sync::Arc;
use thiserror::Error;

#[derive(Error, Debug)]
#[non_exhaustive]
pub enum SettingsError {
    #[error(transparent)]
    Repository(#[from] ModelError),

    #[error("unknown setting key: {0}")]
    InvalidSettingKey(String),

    #[error("invalid value for {key}: {detail}")]
    InvalidValue { key: String, detail: String },

    #[error("unknown provider: {0}")]
    UnknownProvider(String),

    #[error("{0}")]
    InvalidCredentials(String),

    #[error("write actor is not configured")]
    WriteActorNotConfigured,
}

#[derive(Clone, PartialEq)]
pub struct EditableSettingInfo {
    pub key: &'static str,
    pub kind: SettingKind,
    pub value: Value,
    pub source: Source,
    pub restart_required: bool,
    pub section: SettingSection,
    /// Recorded outcome for the effective provider key, when this is a
    /// keyed-provider secret that has been validated or rejected.
    pub credential_status: Option<CredentialDisposition>,
}

impl std::fmt::Debug for EditableSettingInfo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let value = if self.kind.is_secret() {
            Value::String("<redacted>".to_owned())
        } else {
            self.value.clone()
        };
        f.debug_struct("EditableSettingInfo")
            .field("key", &self.key)
            .field("kind", &self.kind)
            .field("value", &value)
            .field("source", &self.source)
            .field("restart_required", &self.restart_required)
            .field("section", &self.section)
            .field("credential_status", &self.credential_status)
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ReadOnlySettingInfo {
    pub key: &'static str,
    pub value: Value,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SettingsSnapshot {
    pub editable: Vec<EditableSettingInfo>,
    pub read_only: Vec<ReadOnlySettingInfo>,
    /// True while the hot provider gateway rebuild triggered by a setting
    /// change is still running.
    pub provider_gateway_pending: bool,
    /// Generic admin-facing error when the latest provider gateway rebuild was
    /// rejected and the previous gateway remains active.
    pub provider_gateway_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SettingApplied {
    pub key: String,
    pub value: Value,
    pub source: Source,
    pub restart_required: bool,
}

#[derive(Clone)]
pub struct SettingsService {
    store: Arc<ConfigStore>,
    write_actor: Option<WriteActorHandle>,
    events: Option<crate::events::EventBus>,
    credential_validator: Option<Arc<dyn ProviderCredentialValidator>>,
    credential_state: Option<Arc<ProviderCredentialState>>,
}

impl SettingsService {
    pub fn new(store: Arc<ConfigStore>) -> Self {
        Self {
            store,
            write_actor: None,
            events: None,
            credential_validator: None,
            credential_state: None,
        }
    }

    pub fn with_write_actor(mut self, handle: WriteActorHandle) -> Self {
        self.write_actor = Some(handle);
        self
    }

    /// Needed so `settings.updated` reaches subscribers.
    pub fn with_events(mut self, events: crate::events::EventBus) -> Self {
        self.events = Some(events);
        self
    }

    /// Inject the async validator used before persisting provider credentials.
    pub fn with_credential_validator(
        mut self,
        validator: Arc<dyn ProviderCredentialValidator>,
    ) -> Self {
        self.credential_validator = Some(validator);
        self
    }

    /// Share the credential outcome memory with the hot gateway runtime so a
    /// key save validates once and the rebuild trusts the recorded result.
    pub fn with_credential_state(mut self, state: Arc<ProviderCredentialState>) -> Self {
        self.credential_state = Some(state);
        self
    }

    fn wa(&self) -> Result<&WriteActorHandle, SettingsError> {
        self.write_actor
            .as_ref()
            .ok_or(SettingsError::WriteActorNotConfigured)
    }

    pub fn store(&self) -> &Arc<ConfigStore> {
        &self.store
    }

    /// Every editable setting with provenance, plus read-only display values.
    /// The device scan is blocking filesystem I/O, so it runs via
    /// `spawn_blocking`.
    pub async fn get_all(&self) -> SettingsSnapshot {
        let editable = self
            .store
            .defs()
            .iter()
            .map(|def| {
                let value = self.store.get(def);
                let credential_status =
                    ProviderCredential::from_setting_key(def.key).and_then(|provider| {
                        let key = value.as_str()?;
                        self.credential_state.as_ref()?.lookup(provider, key)
                    });
                EditableSettingInfo {
                    key: def.key,
                    kind: def.kind,
                    value,
                    source: self.store.source(def),
                    restart_required: !def.hot,
                    section: def.section,
                    credential_status,
                }
            })
            .collect();

        let config = self.store.effective();
        let provider_names = {
            let mut names: Vec<String> = Vec::new();
            for cfg in [
                &config.providers.movie,
                &config.providers.tv,
                &config.providers.music,
            ] {
                for entry in cfg
                    .match_providers
                    .iter()
                    .chain(cfg.field_enrichers.iter())
                    .chain(cfg.artwork_fetchers.iter())
                {
                    if entry.key.is_some() {
                        names.push(entry.name.clone());
                    }
                }
            }
            names.sort();
            names.dedup();
            names
        };

        let mut read_only = vec![
            ReadOnlySettingInfo {
                key: "server.bind_address",
                value: serde_json::json!(config.server.bind_address.to_string()),
            },
            ReadOnlySettingInfo {
                key: "server.port",
                value: serde_json::json!(config.server.port),
            },
            ReadOnlySettingInfo {
                key: "server.tls_enabled",
                value: serde_json::json!(
                    config.server.tls_cert_path.is_some() && config.server.tls_key_path.is_some()
                ),
            },
            ReadOnlySettingInfo {
                key: "server.public_url",
                value: serde_json::json!(config.server.public_url),
            },
            ReadOnlySettingInfo {
                key: "database.path",
                value: serde_json::json!(config.database.path.to_string_lossy()),
            },
            ReadOnlySettingInfo {
                key: "database.backups_dir",
                value: serde_json::json!(config.database.backups_dir.to_string_lossy()),
            },
            ReadOnlySettingInfo {
                key: "database.events_path",
                value: serde_json::json!(config.database.events_path.to_string_lossy()),
            },
            ReadOnlySettingInfo {
                key: "logging.file",
                value: serde_json::json!(config.logging.file),
            },
            ReadOnlySettingInfo {
                key: "downloads.cache_dir",
                value: serde_json::json!(config.downloads.cache_dir.to_string_lossy()),
            },
            ReadOnlySettingInfo {
                key: "subtitles.cache_dir",
                value: serde_json::json!(config.subtitles.cache_dir.to_string_lossy()),
            },
            ReadOnlySettingInfo {
                key: "hls.cache_dir",
                value: serde_json::json!(config.hls.cache_dir.to_string_lossy()),
            },
            ReadOnlySettingInfo {
                key: "trickplay.cache_dir",
                value: serde_json::json!(config.trickplay.cache_dir.to_string_lossy()),
            },
            ReadOnlySettingInfo {
                key: "remux.cache_dir",
                value: serde_json::json!(config.remux.cache_dir.to_string_lossy()),
            },
            ReadOnlySettingInfo {
                key: "images.cache_dir",
                value: serde_json::json!(config.images.cache_dir.to_string_lossy()),
            },
            ReadOnlySettingInfo {
                key: "oidc.enabled",
                value: serde_json::json!(config.oidc.issuer_url.is_some()),
            },
            ReadOnlySettingInfo {
                key: "oidc.issuer_url",
                value: serde_json::json!(config.oidc.issuer_url),
            },
            ReadOnlySettingInfo {
                key: "providers.configured",
                value: serde_json::json!(provider_names),
            },
        ];

        // `read_dir` over /proc, /dev and sysfs is blocking I/O; the rule is
        // unconditional even though the scan is sub-ms on real machines.
        let devices = tokio::task::spawn_blocking(mariner_media::hardware::detect_devices)
            .await
            .unwrap_or_default();
        read_only.push(ReadOnlySettingInfo {
            key: "hardware.devices",
            value: serde_json::to_value(devices).unwrap_or_default(),
        });

        let gateway_status = self
            .credential_state
            .as_ref()
            .map(|state| state.gateway_status());
        SettingsSnapshot {
            editable,
            read_only,
            provider_gateway_pending: gateway_status.as_ref().is_some_and(|status| status.pending),
            provider_gateway_error: gateway_status.and_then(|status| status.error),
        }
    }

    /// Persist the override, mutate the store, then publish
    /// `settings.updated`. Provider credentials are validated before the
    /// override is written; transient failures are stored and logged.
    pub async fn set(&self, key: &str, value: Value) -> Result<SettingApplied, SettingsError> {
        let def = self.lookup(key)?;
        validate_setting(def, &value).map_err(|e| SettingsError::InvalidValue {
            key: key.to_owned(),
            detail: e.to_string(),
        })?;

        if let Some(provider) = ProviderCredential::from_setting_key(def.key)
            && let Some(secret) = value.as_str()
            && !secret.is_empty()
        {
            let check = self.run_validation(provider, secret).await;
            if let Some(state) = &self.credential_state {
                state.record(provider, secret, &check);
            }
            match check {
                CredentialCheck::Valid => {}
                CredentialCheck::Unverified { .. } => {
                    tracing::warn!(
                        provider = provider.as_str(),
                        "provider credential could not be verified; storing key"
                    );
                }
                CredentialCheck::Invalid { detail } => {
                    tracing::warn!(
                        provider = provider.as_str(),
                        "provider credential rejected; not storing key"
                    );
                    return Err(SettingsError::InvalidCredentials(detail));
                }
            }
        }

        app_setting::upsert(
            self.wa()?,
            key,
            &value.to_string(),
            crate::util::now_secs()?,
        )
        .await?;
        self.store
            .set(def, &value)
            .map_err(|e| SettingsError::InvalidValue {
                key: key.to_owned(),
                detail: e.to_string(),
            })?;

        if let Some(bus) = &self.events {
            bus.publish(&crate::events::SettingsUpdated {
                key: key.to_owned(),
                value: Self::redacted_value(def, &value),
            })
            .await;
        }

        Ok(SettingApplied {
            key: key.to_owned(),
            value: Self::redacted_value(def, &self.store.get(def)),
            source: Source::Db,
            restart_required: !def.hot,
        })
    }

    /// Restores the file/env/default value. Idempotent: resetting a key with
    /// no override is a no-op, not an error.
    pub async fn reset(&self, key: &str) -> Result<SettingApplied, SettingsError> {
        let def = self.lookup(key)?;
        app_setting::delete(self.wa()?, key).await?;
        self.store.reset(def);

        if let Some(bus) = &self.events {
            bus.publish(&crate::events::SettingsUpdated {
                key: key.to_owned(),
                value: Self::redacted_value(def, &self.store.get(def)),
            })
            .await;
        }

        Ok(SettingApplied {
            key: key.to_owned(),
            value: Self::redacted_value(def, &self.store.get(def)),
            source: self.store.source(def),
            restart_required: !def.hot,
        })
    }

    /// Validate a provider credential without persisting it. Invalid
    /// credentials are an error; a transient failure returns `Unverified` and
    /// is logged for follow-up.
    pub async fn validate_provider_credential(
        &self,
        provider_name: &str,
        key: &str,
    ) -> Result<ProviderCredentialStatus, SettingsError> {
        let provider = ProviderCredential::parse(provider_name)
            .ok_or_else(|| SettingsError::UnknownProvider(provider_name.to_owned()))?;
        if key.trim().is_empty() {
            return Err(SettingsError::InvalidCredentials(
                "API key must not be empty".to_owned(),
            ));
        }
        if key.len() > MAX_PROVIDER_KEY_BYTES {
            return Err(SettingsError::InvalidCredentials(format!(
                "API key must be at most {MAX_PROVIDER_KEY_BYTES} bytes"
            )));
        }
        match self.run_validation(provider, key).await {
            CredentialCheck::Valid => Ok(ProviderCredentialStatus::Valid),
            CredentialCheck::Unverified { .. } => {
                tracing::warn!(
                    provider = provider.as_str(),
                    "provider credential validation was unverified"
                );
                Ok(ProviderCredentialStatus::Unverified)
            }
            CredentialCheck::Invalid { detail } => {
                tracing::warn!(
                    provider = provider.as_str(),
                    "provider credential validation failed"
                );
                Err(SettingsError::InvalidCredentials(detail))
            }
        }
    }

    async fn run_validation(&self, provider: ProviderCredential, key: &str) -> CredentialCheck {
        let Some(validator) = &self.credential_validator else {
            return CredentialCheck::Unverified {
                detail: "no credential validator configured".to_owned(),
            };
        };
        validator.validate(provider, key).await
    }

    /// Secret settings are write-only: their raw value must never reach the
    /// shared bus (SSE, webhooks, activity feed), so only `Null` is published.
    fn redacted_value(def: &SettingDef, value: &Value) -> Value {
        if def.kind.is_secret() {
            Value::Null
        } else {
            value.clone()
        }
    }

    /// Unknown keys are a 422 at the API boundary.
    fn lookup(&self, key: &str) -> Result<&'static SettingDef, SettingsError> {
        crate::config::find_setting_def(key)
            .ok_or_else(|| SettingsError::InvalidSettingKey(key.to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config_store::ConfigStore;
    use std::sync::Mutex;

    struct ScriptedValidator {
        result: CredentialCheck,
        calls: Mutex<Vec<(ProviderCredential, String)>>,
    }

    impl ScriptedValidator {
        fn new(result: CredentialCheck) -> Self {
            Self {
                result,
                calls: Mutex::new(Vec::new()),
            }
        }
    }

    #[async_trait::async_trait]
    impl ProviderCredentialValidator for ScriptedValidator {
        async fn validate(&self, provider: ProviderCredential, key: &str) -> CredentialCheck {
            self.calls.lock().unwrap().push((provider, key.to_owned()));
            self.result.clone()
        }
    }

    fn store() -> Arc<ConfigStore> {
        let base = crate::config::Config::default();
        Arc::new(ConfigStore::new(
            base.clone(),
            base.clone(),
            base,
            std::collections::HashMap::new(),
        ))
    }

    #[test]
    fn secret_settings_are_redacted_from_published_events() {
        let secret = crate::config::find_setting_def("subtitles.opensubtitles.api_key")
            .expect("secret setting def");
        let provider_key = crate::config::find_setting_def("providers.tmdb.key")
            .expect("provider secret setting def");
        let plain = crate::config::find_setting_def("server.name").expect("plain setting def");
        assert_eq!(
            SettingsService::redacted_value(secret, &serde_json::json!("sk-live-secret")),
            serde_json::Value::Null,
            "secret values must never be published"
        );
        assert_eq!(
            SettingsService::redacted_value(provider_key, &serde_json::json!("tmdb-secret")),
            serde_json::Value::Null,
            "provider keys must never be published"
        );
        assert_eq!(
            SettingsService::redacted_value(plain, &serde_json::json!("Box")),
            serde_json::json!("Box")
        );
    }

    #[tokio::test]
    async fn provider_key_set_rejects_invalid_credentials_without_persisting() {
        let db = crate::test_support::test_db().await;
        let validator = Arc::new(ScriptedValidator::new(CredentialCheck::Invalid {
            detail: "TMDb authentication failed".to_owned(),
        }));
        let service = SettingsService::new(store())
            .with_write_actor(db.handle.clone())
            .with_credential_validator(validator.clone());

        let error = service
            .set("providers.tmdb.key", serde_json::json!("bad-key"))
            .await
            .expect_err("invalid provider key must be rejected");
        assert!(matches!(error, SettingsError::InvalidCredentials(_)));
        assert!(
            mariner_db::models::app_setting::find_all(&db.pool)
                .await
                .unwrap()
                .is_empty(),
            "rejected key must not be persisted"
        );
        let calls = validator.calls.lock().unwrap();
        assert_eq!(
            calls.as_slice(),
            &[(ProviderCredential::Tmdb, "bad-key".to_owned())]
        );
    }

    #[tokio::test]
    async fn provider_key_set_stores_unverified_credential_and_logs() {
        let db = crate::test_support::test_db().await;
        let validator = Arc::new(ScriptedValidator::new(CredentialCheck::Unverified {
            detail: "timed out".to_owned(),
        }));
        let service = SettingsService::new(store())
            .with_write_actor(db.handle.clone())
            .with_credential_validator(validator);

        let applied = service
            .set("providers.tvdb.key", serde_json::json!("tvdb-key"))
            .await
            .expect("transient failure is accepted");
        assert_eq!(applied.key, "providers.tvdb.key");
        assert_eq!(applied.value, serde_json::Value::Null);
        let rows = mariner_db::models::app_setting::find_all(&db.pool)
            .await
            .unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].key, "providers.tvdb.key");
    }

    #[tokio::test]
    async fn provider_key_validation_boundary_and_credential_status() {
        let db = crate::test_support::test_db().await;
        let state = Arc::new(ProviderCredentialState::new());
        let validator = Arc::new(ScriptedValidator::new(CredentialCheck::Unverified {
            detail: "timeout".to_owned(),
        }));
        let service = SettingsService::new(store())
            .with_write_actor(db.handle.clone())
            .with_credential_validator(validator.clone())
            .with_credential_state(state);
        let exact = "k".repeat(crate::config::MAX_PROVIDER_KEY_BYTES);
        assert_eq!(
            service
                .validate_provider_credential("tmdb", &exact)
                .await
                .unwrap(),
            ProviderCredentialStatus::Unverified
        );
        assert_eq!(validator.calls.lock().unwrap().len(), 1);

        let overlong = "k".repeat(crate::config::MAX_PROVIDER_KEY_BYTES + 1);
        assert!(matches!(
            service
                .validate_provider_credential("tmdb", &overlong)
                .await,
            Err(SettingsError::InvalidCredentials(_))
        ));
        assert_eq!(
            validator.calls.lock().unwrap().len(),
            1,
            "overlong keys are rejected before any network validation"
        );

        service
            .set("providers.tmdb.key", serde_json::json!(exact))
            .await
            .expect("unverified key saves");
        let snapshot = service.get_all().await;
        let entry = snapshot
            .editable
            .iter()
            .find(|entry| entry.key == "providers.tmdb.key")
            .expect("provider key entry");
        assert_eq!(
            entry.credential_status,
            Some(CredentialDisposition::Unverified)
        );
    }

    #[tokio::test]
    async fn provider_key_set_stores_valid_credential() {
        let db = crate::test_support::test_db().await;
        let validator = Arc::new(ScriptedValidator::new(CredentialCheck::Valid));
        let service = SettingsService::new(store())
            .with_write_actor(db.handle.clone())
            .with_credential_validator(validator);

        service
            .set("providers.tmdb.key", serde_json::json!("good-key"))
            .await
            .expect("valid key saves");
        let rows = mariner_db::models::app_setting::find_all(&db.pool)
            .await
            .unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].key, "providers.tmdb.key");
    }

    #[tokio::test]
    async fn validate_provider_credential_maps_tri_state() {
        let valid = SettingsService::new(store())
            .with_credential_validator(Arc::new(ScriptedValidator::new(CredentialCheck::Valid)));
        assert_eq!(
            valid
                .validate_provider_credential("tmdb", "key")
                .await
                .unwrap(),
            ProviderCredentialStatus::Valid
        );

        let unverified = SettingsService::new(store()).with_credential_validator(Arc::new(
            ScriptedValidator::new(CredentialCheck::Unverified {
                detail: "offline".to_owned(),
            }),
        ));
        assert_eq!(
            unverified
                .validate_provider_credential("tvdb", "key")
                .await
                .unwrap(),
            ProviderCredentialStatus::Unverified
        );

        let invalid = SettingsService::new(store()).with_credential_validator(Arc::new(
            ScriptedValidator::new(CredentialCheck::Invalid {
                detail: "rejected".to_owned(),
            }),
        ));
        assert!(matches!(
            invalid.validate_provider_credential("tmdb", "key").await,
            Err(SettingsError::InvalidCredentials(_))
        ));
        assert!(matches!(
            valid.validate_provider_credential("tvmaze", "key").await,
            Err(SettingsError::UnknownProvider(_))
        ));
        assert!(matches!(
            valid.validate_provider_credential("tmdb", "   ").await,
            Err(SettingsError::InvalidCredentials(_))
        ));
    }
}
