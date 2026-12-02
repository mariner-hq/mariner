//! Settings service — runtime config management.
//!
//! One business capability: reading, applying, and resetting runtime settings
//! through the [`ConfigStore`], with persistence in `app_settings`, the
//! provenance answer (`source`), and the `settings.updated` event.

use crate::config::{SettingDef, SettingKind, SettingSection, validate_setting};
use crate::config_store::{ConfigStore, Source};
use mariner_db::models::app_setting;
use mariner_db::models::error::ModelError;
use mariner_db::write_actor::WriteActorHandle;
use serde_json::Value;
use std::sync::Arc;
use thiserror::Error;

/// Errors from the settings service.
#[derive(Error, Debug)]
#[non_exhaustive]
pub enum SettingsError {
    /// A repository error surfaced by the underlying query.
    #[error(transparent)]
    Repository(#[from] ModelError),

    /// The dotted key is not in the editable-setting registry.
    #[error("unknown setting key: {0}")]
    InvalidSettingKey(String),

    /// The value failed the setting's type/range validation.
    #[error("invalid value for {key}: {detail}")]
    InvalidValue { key: String, detail: String },

    /// The single-writer handle was not attached.
    #[error("write actor is not configured")]
    WriteActorNotConfigured,
}

/// One editable setting as exposed to the settings UI.
#[derive(Debug, Clone, PartialEq)]
pub struct EditableSettingInfo {
    pub key: &'static str,
    pub kind: SettingKind,
    pub value: Value,
    pub source: Source,
    pub restart_required: bool,
    pub section: SettingSection,
}

/// One read-only setting displayed for context (never editable).
#[derive(Debug, Clone, PartialEq)]
pub struct ReadOnlySettingInfo {
    pub key: &'static str,
    pub value: Value,
}

/// The full settings snapshot: editable entries + read-only display values.
#[derive(Debug, Clone, PartialEq)]
pub struct SettingsSnapshot {
    pub editable: Vec<EditableSettingInfo>,
    pub read_only: Vec<ReadOnlySettingInfo>,
}

/// Result of a successful set/reset — what the UI should display next.
#[derive(Debug, Clone, PartialEq)]
pub struct SettingApplied {
    pub key: String,
    pub value: Value,
    pub source: Source,
    pub restart_required: bool,
}

/// Runtime settings management: read, apply, reset via the store.
#[derive(Clone)]
pub struct SettingsService {
    store: Arc<ConfigStore>,
    write_actor: Option<WriteActorHandle>,
    events: Option<crate::events::EventBus>,
}

impl SettingsService {
    pub fn new(store: Arc<ConfigStore>) -> Self {
        Self {
            store,
            write_actor: None,
            events: None,
        }
    }

    /// Attach the write actor. Called from the binary crate.
    pub fn with_write_actor(mut self, handle: WriteActorHandle) -> Self {
        self.write_actor = Some(handle);
        self
    }

    /// Attach the event bus so `settings.updated` reaches subscribers.
    pub fn with_events(mut self, events: crate::events::EventBus) -> Self {
        self.events = Some(events);
        self
    }

    fn wa(&self) -> Result<&WriteActorHandle, SettingsError> {
        self.write_actor
            .as_ref()
            .ok_or(SettingsError::WriteActorNotConfigured)
    }

    /// The store backing this service.
    pub fn store(&self) -> &Arc<ConfigStore> {
        &self.store
    }

    /// Full snapshot: every editable setting with provenance, plus the
    /// read-only display values (bind/port, TLS, cache dirs, providers, and
    /// the detected acceleration devices). The device scan is filesystem I/O
    ///  so it runs via
    /// `spawn_blocking`, mirroring `hardware::device_fingerprint`.
    pub async fn get_all(&self) -> SettingsSnapshot {
        let editable = self
            .store
            .defs()
            .iter()
            .map(|def| EditableSettingInfo {
                key: def.key,
                kind: def.kind,
                value: self.store.get(def),
                source: self.store.source(def),
                restart_required: !def.hot,
                section: def.section,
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

        // The device scan (`read_dir` over /proc + /dev + sysfs) is blocking
        // filesystem I/O — requires spawn_blocking in async handlers.
        // The scan is cheap (sub-ms on real machines), but the rule is
        // unconditional; the same pattern as `hardware::device_fingerprint`.
        let devices = tokio::task::spawn_blocking(mariner_media::hardware::detect_devices)
            .await
            .unwrap_or_default();
        read_only.push(ReadOnlySettingInfo {
            key: "hardware.devices",
            value: serde_json::to_value(devices).unwrap_or_default(),
        });

        SettingsSnapshot {
            editable,
            read_only,
        }
    }

    /// Apply a new value: persist the override, mutate the store, fire the
    /// hot hook, publish `settings.updated`.
    pub async fn set(&self, key: &str, value: Value) -> Result<SettingApplied, SettingsError> {
        let def = self.lookup(key)?;
        validate_setting(def, &value).map_err(|e| SettingsError::InvalidValue {
            key: key.to_owned(),
            detail: e.to_string(),
        })?;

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

    /// Remove an override and restore the file/env/default value. Idempotent —
    /// resetting a key with no override is a no-op, not an error.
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

    /// The value to publish on the `settings.updated` event. Secret settings
    /// are write-only: their raw value must never reach the shared bus (SSE,
    /// webhooks, activity feed), so only a redacted marker is published.
    fn redacted_value(def: &SettingDef, value: &Value) -> Value {
        if def.kind.is_secret() {
            Value::Null
        } else {
            value.clone()
        }
    }

    /// Look up a setting def by key — 422 for unknown keys.
    fn lookup(&self, key: &str) -> Result<&'static SettingDef, SettingsError> {
        crate::config::find_setting_def(key)
            .ok_or_else(|| SettingsError::InvalidSettingKey(key.to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_settings_are_redacted_from_published_events() {
        let secret = crate::config::find_setting_def("subtitles.opensubtitles.api_key")
            .expect("secret setting def");
        let plain = crate::config::find_setting_def("server.name").expect("plain setting def");
        assert_eq!(
            SettingsService::redacted_value(secret, &serde_json::json!("sk-live-secret")),
            serde_json::Value::Null,
            "secret values must never be published"
        );
        assert_eq!(
            SettingsService::redacted_value(plain, &serde_json::json!("Box")),
            serde_json::json!("Box")
        );
    }
}
