//! Hot provider configuration: validates changed credentials and swaps the
//! enrichment gateway without rebuilding the rest of the service.

use super::metadata::{GatewayKeys, build_gateway_with_keys};
use crate::config::{Config, SettingDef};
use crate::config_store::ConfigStore;
use crate::services::{
    CredentialCheck, CredentialDisposition, GatewayHandle, ProviderCredential,
    ProviderCredentialState, ProviderCredentialValidator,
};
use mariner_providers::{ProviderCooldownRegistry, ProviderPacerRegistry};
use serde_json::Value;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};

/// The editable settings whose changes rebuild the provider gateway.
pub(crate) fn is_provider_config_key(key: &str) -> bool {
    ProviderCredential::ALL
        .iter()
        .any(|provider| key == provider.setting_key() || key == provider.enabled_setting_key())
        || key == "providers.tvmaze.enabled"
}

fn set_key(keys: &mut GatewayKeys, provider: ProviderCredential, key: Option<String>) {
    match provider {
        ProviderCredential::Tmdb => keys.tmdb = key,
        ProviderCredential::Tvdb => keys.tvdb = key,
    }
}

async fn check_credential(
    provider: ProviderCredential,
    key: &str,
    validator: &dyn ProviderCredentialValidator,
) -> CredentialCheck {
    let check = validator.validate(provider, key).await;
    match &check {
        CredentialCheck::Valid => {}
        CredentialCheck::Unverified => tracing::warn!(
            provider = provider.as_str(),
            "provider credential could not be verified; accepting provisionally"
        ),
        CredentialCheck::Invalid { .. } => {
            // Never log provider-supplied detail here: it could echo request input.
            tracing::warn!(provider = provider.as_str(), "provider credential rejected");
        }
    }
    check
}

fn acceptable(check: &CredentialCheck) -> bool {
    !matches!(check, CredentialCheck::Invalid { .. })
}

#[derive(Clone)]
pub struct ProviderGatewayRuntime {
    store: Weak<ConfigStore>,
    handle: GatewayHandle,
    pacers: ProviderPacerRegistry,
    cooldowns: ProviderCooldownRegistry,
    validator: Arc<dyn ProviderCredentialValidator>,
    rebuild_lock: Arc<tokio::sync::Mutex<()>>,
    generation: Arc<AtomicU64>,
    state: Arc<ProviderCredentialState>,
}

impl ProviderGatewayRuntime {
    /// Validate the configured provider keys, build the initial gateway, and
    /// register the hot-config hooks against `store` via a weak reference.
    pub async fn boot(
        store: &Arc<ConfigStore>,
        validator: Arc<dyn ProviderCredentialValidator>,
        state: Arc<ProviderCredentialState>,
    ) -> Self {
        let config = store.effective();
        let mut keys = GatewayKeys::default();

        for provider in ProviderCredential::ALL {
            let name = provider.as_str();
            if !config.providers.provider_enabled(name) {
                continue;
            }
            let Some(key) = config.providers.enabled_key(name) else {
                continue;
            };
            match state.lookup(provider, &key) {
                Some(CredentialDisposition::Valid | CredentialDisposition::Unverified) => {
                    set_key(&mut keys, provider, Some(key));
                }
                Some(CredentialDisposition::Rejected) => {
                    tracing::warn!(
                        provider = name,
                        "provider key previously rejected; provider omitted"
                    );
                }
                None => {
                    let check = check_credential(provider, &key, validator.as_ref()).await;
                    state.record(provider, &key, &check);
                    if acceptable(&check) {
                        set_key(&mut keys, provider, Some(key));
                    } else {
                        tracing::warn!(
                            provider = name,
                            "provider key rejected at startup; provider omitted"
                        );
                    }
                }
            }
        }

        let pacers = ProviderPacerRegistry::new();
        let cooldowns = ProviderCooldownRegistry::new();
        let gateway = build_gateway_with_keys(&config, &keys, pacers.clone(), cooldowns.clone());
        let runtime = Self {
            store: Arc::downgrade(store),
            handle: GatewayHandle::new(gateway),
            pacers,
            cooldowns,
            validator,
            rebuild_lock: Arc::new(tokio::sync::Mutex::new(())),
            generation: Arc::new(AtomicU64::new(0)),
            state,
        };
        runtime.register_hooks(store);
        runtime
    }

    pub fn gateway_handle(&self) -> GatewayHandle {
        self.handle.clone()
    }

    fn register_hooks(&self, store: &Arc<ConfigStore>) {
        let runtime = self.clone();
        let hook = Arc::new(move |def: &SettingDef, _value: &Value| {
            if is_provider_config_key(def.key) {
                runtime.schedule_rebuild();
            }
        });
        store.add_on_apply(hook);
    }

    fn schedule_rebuild(&self) {
        self.state.begin_rebuild();
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            let message =
                "Provider configuration changed outside a Tokio runtime; gateway not rebuilt."
                    .to_owned();
            tracing::warn!("{message}");
            self.state.finish_rebuild(Some(message));
            return;
        };
        let sequence = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        let runtime = self.clone();
        handle.spawn(async move {
            runtime.rebuild_if_latest(sequence).await;
        });
    }

    async fn rebuild_if_latest(&self, sequence: u64) {
        let _guard = self.rebuild_lock.lock().await;
        if self.generation.load(Ordering::SeqCst) != sequence {
            return;
        }
        let Some(store) = self.store.upgrade() else {
            self.state.finish_rebuild(None);
            return;
        };
        let config = store.effective();
        let prepared = self.prepare_keys(&config).await;
        if self.generation.load(Ordering::SeqCst) != sequence {
            return;
        }
        let gateway = build_gateway_with_keys(
            &config,
            &prepared.keys,
            self.pacers.clone(),
            self.cooldowns.clone(),
        );
        if self.generation.load(Ordering::SeqCst) != sequence {
            return;
        }
        // Always swap: a rejected provider is omitted from the new gateway
        // instead of leaving the old gateway (and its old credentials) active.
        self.handle.replace(gateway);
        let error = if prepared.rejected.is_empty() {
            None
        } else {
            let names: Vec<&str> = prepared
                .rejected
                .iter()
                .map(|provider| provider.as_str())
                .collect();
            for name in &names {
                tracing::warn!(
                    provider = name,
                    "provider configuration rejected; provider omitted from active gateway"
                );
            }
            Some(format!(
                "Provider configuration for {} was rejected; {} omitted from the active gateway.",
                names.join(", "),
                if names.len() == 1 {
                    "provider"
                } else {
                    "providers"
                }
            ))
        };
        self.state.finish_rebuild(error);
        tracing::info!("provider gateway rebuilt from updated config");
    }

    async fn prepare_keys(&self, config: &Config) -> PreparedKeys {
        let mut keys = GatewayKeys::default();
        let mut rejected = Vec::new();

        for provider in ProviderCredential::ALL {
            let name = provider.as_str();
            if !config.providers.provider_enabled(name) {
                continue;
            }
            let Some(key) = config.providers.enabled_key(name) else {
                continue;
            };
            match self.state.lookup(provider, &key) {
                Some(CredentialDisposition::Valid | CredentialDisposition::Unverified) => {
                    set_key(&mut keys, provider, Some(key));
                }
                Some(CredentialDisposition::Rejected) => {
                    tracing::warn!(
                        provider = name,
                        "provider key previously rejected; provider omitted"
                    );
                }
                None => {
                    let check = check_credential(provider, &key, self.validator.as_ref()).await;
                    self.state.record(provider, &key, &check);
                    if acceptable(&check) {
                        set_key(&mut keys, provider, Some(key));
                    } else {
                        rejected.push(provider);
                    }
                }
            }
        }
        PreparedKeys { keys, rejected }
    }
}

struct PreparedKeys {
    keys: GatewayKeys,
    rejected: Vec<ProviderCredential>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::LibraryType;
    use crate::config::find_setting_def;
    use serde_json::json;
    use std::collections::HashMap;
    use std::sync::Mutex;
    use std::time::Duration;

    type OutcomeFn = dyn Fn(ProviderCredential, &str) -> CredentialCheck + Send + Sync;

    struct ScriptedValidator {
        calls: Mutex<Vec<(ProviderCredential, String)>>,
        outcome: Box<OutcomeFn>,
    }

    impl ScriptedValidator {
        fn new(
            outcome: impl Fn(ProviderCredential, &str) -> CredentialCheck + Send + Sync + 'static,
        ) -> Arc<Self> {
            Arc::new(Self {
                calls: Mutex::new(Vec::new()),
                outcome: Box::new(outcome),
            })
        }

        fn calls(&self) -> Vec<(ProviderCredential, String)> {
            self.calls
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .clone()
        }
    }

    #[async_trait::async_trait]
    impl ProviderCredentialValidator for ScriptedValidator {
        async fn validate(&self, provider: ProviderCredential, key: &str) -> CredentialCheck {
            self.calls
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .push((provider, key.to_owned()));
            (self.outcome)(provider, key)
        }
    }

    fn store_with(config: Config) -> Arc<ConfigStore> {
        let base = config.clone();
        Arc::new(ConfigStore::new(
            config,
            base,
            Config::default(),
            HashMap::new(),
        ))
    }

    fn def(key: &str) -> &'static SettingDef {
        find_setting_def(key).expect("known setting key")
    }

    fn validator_accepting_all() -> Arc<ScriptedValidator> {
        ScriptedValidator::new(|_, _| CredentialCheck::Valid)
    }

    async fn wait_until(mut condition: impl FnMut() -> bool) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        loop {
            if condition() {
                return;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out waiting for provider gateway rebuild"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    fn has_provider(handle: &GatewayHandle, name: &str) -> bool {
        handle
            .snapshot()
            .match_provider_names()
            .iter()
            .any(|provider| provider == name)
    }

    #[tokio::test]
    async fn changing_provider_key_rebuilds_gateway_without_restart() {
        let store = store_with(Config::default());
        let validator = validator_accepting_all();
        let runtime = ProviderGatewayRuntime::boot(
            &store,
            validator.clone(),
            Arc::new(ProviderCredentialState::default()),
        )
        .await;
        let handle = runtime.gateway_handle();
        let before = handle.snapshot();
        assert!(!has_provider(&handle, "tmdb"));

        store
            .set(def("providers.tmdb.key"), &json!("tmdb-new-key"))
            .expect("set provider key");

        wait_until(|| has_provider(&handle, "tmdb")).await;
        let after = handle.snapshot();
        assert!(
            !Arc::ptr_eq(&before, &after),
            "a provider key change must swap the gateway"
        );
        assert!(
            validator
                .calls()
                .iter()
                .any(|(provider, key)| *provider == ProviderCredential::Tmdb
                    && key == "tmdb-new-key"),
            "the new key must be validated before the swap"
        );
    }

    #[tokio::test]
    async fn invalid_key_omits_provider_instead_of_keeping_old_gateway() {
        let mut config = Config::default();
        config
            .providers
            .set_provider_key("tmdb", Some("good-key".to_owned()));
        let store = store_with(config);
        let validator = ScriptedValidator::new(|_, key| {
            if key == "good-key" {
                CredentialCheck::Valid
            } else {
                CredentialCheck::Invalid {
                    detail: "rejected".to_owned(),
                }
            }
        });
        let state = Arc::new(ProviderCredentialState::default());
        let runtime = ProviderGatewayRuntime::boot(&store, validator, state.clone()).await;
        let handle = runtime.gateway_handle();
        assert!(has_provider(&handle, "tmdb"));
        let working = handle.snapshot();

        store
            .set(def("providers.tmdb.key"), &json!("bad-key"))
            .expect("set invalid provider key");

        wait_until(|| {
            let status = state.gateway_status();
            !status.pending && status.error.is_some()
        })
        .await;
        assert!(
            !Arc::ptr_eq(&working, &handle.snapshot()),
            "a rejected key must swap in a gateway without the rejected provider"
        );
        assert!(
            !has_provider(&handle, "tmdb"),
            "the old working key must not remain active after a rejected rotation"
        );
    }

    #[tokio::test]
    async fn rejected_provider_is_omitted_while_other_provider_remains() {
        let mut config = Config::default();
        config
            .providers
            .set_provider_key("tmdb", Some("good-tmdb-key".to_owned()));
        config
            .providers
            .set_provider_key("tvdb", Some("good-tvdb-key".to_owned()));
        let store = store_with(config);
        let validator = ScriptedValidator::new(|_, key| {
            if key.starts_with("good-") {
                CredentialCheck::Valid
            } else {
                CredentialCheck::Invalid {
                    detail: "rejected".to_owned(),
                }
            }
        });
        let state = Arc::new(ProviderCredentialState::default());
        let runtime = ProviderGatewayRuntime::boot(&store, validator, state.clone()).await;
        let handle = runtime.gateway_handle();
        assert!(has_provider(&handle, "tmdb"));
        assert!(has_provider(&handle, "tvdb"));

        store
            .set(def("providers.tmdb.key"), &json!("bad-tmdb-key"))
            .expect("set invalid tmdb key");
        wait_until(|| {
            let status = state.gateway_status();
            !status.pending && status.error.is_some()
        })
        .await;

        assert!(
            !has_provider(&handle, "tmdb"),
            "rejected provider is omitted"
        );
        assert!(
            has_provider(&handle, "tvdb"),
            "accepted provider remains in the rebuilt gateway"
        );
        assert!(
            state
                .gateway_status()
                .error
                .as_deref()
                .is_some_and(|error| error.contains("tmdb"))
        );
    }

    #[tokio::test]
    async fn transient_validation_failure_is_accepted() {
        let store = store_with(Config::default());
        let validator = ScriptedValidator::new(|_, key| {
            if key == "new-key" {
                CredentialCheck::Unverified
            } else {
                CredentialCheck::Valid
            }
        });
        let runtime = ProviderGatewayRuntime::boot(
            &store,
            validator,
            Arc::new(ProviderCredentialState::default()),
        )
        .await;
        let handle = runtime.gateway_handle();
        let before = handle.snapshot();

        store
            .set(def("providers.tmdb.key"), &json!("new-key"))
            .expect("set unverified provider key");

        wait_until(|| has_provider(&handle, "tmdb")).await;
        assert!(!Arc::ptr_eq(&before, &handle.snapshot()));
    }

    #[tokio::test]
    async fn enabled_toggle_adds_and_removes_provider_on_next_resolve() {
        let store = store_with(Config::default());
        let validator = validator_accepting_all();
        let runtime = ProviderGatewayRuntime::boot(
            &store,
            validator,
            Arc::new(ProviderCredentialState::default()),
        )
        .await;
        let handle = runtime.gateway_handle();
        assert!(!has_provider(&handle, "tvmaze"));
        assert_eq!(
            handle.snapshot().default_provider_for(&LibraryType::Tv),
            None
        );

        store
            .set(def("providers.tvmaze.enabled"), &json!(true))
            .expect("enable tvmaze");
        wait_until(|| has_provider(&handle, "tvmaze")).await;
        assert_eq!(
            handle
                .snapshot()
                .default_provider_for(&LibraryType::Tv)
                .as_deref(),
            Some("tvmaze")
        );

        store
            .set(def("providers.tvmaze.enabled"), &json!(false))
            .expect("disable tvmaze");
        wait_until(|| !has_provider(&handle, "tvmaze")).await;
        assert_eq!(
            handle.snapshot().default_provider_for(&LibraryType::Tv),
            None
        );
    }

    #[tokio::test]
    async fn keyed_provider_enabled_toggle_removes_and_restores_provider() {
        let mut config = Config::default();
        config
            .providers
            .set_provider_key("tmdb", Some("good-key".to_owned()));
        let store = store_with(config);
        let validator = validator_accepting_all();
        let runtime = ProviderGatewayRuntime::boot(
            &store,
            validator,
            Arc::new(ProviderCredentialState::default()),
        )
        .await;
        let handle = runtime.gateway_handle();
        assert!(has_provider(&handle, "tmdb"));

        store
            .set(def("providers.tmdb.enabled"), &json!(false))
            .expect("disable tmdb");
        wait_until(|| !has_provider(&handle, "tmdb")).await;

        store
            .set(def("providers.tmdb.enabled"), &json!(true))
            .expect("enable tmdb");
        wait_until(|| has_provider(&handle, "tmdb")).await;
    }

    #[tokio::test]
    async fn reset_rebuilds_gateway_with_restored_value() {
        let store = store_with(Config::default());
        let validator = validator_accepting_all();
        let runtime = ProviderGatewayRuntime::boot(
            &store,
            validator,
            Arc::new(ProviderCredentialState::default()),
        )
        .await;
        let handle = runtime.gateway_handle();

        store
            .set(def("providers.tvmaze.enabled"), &json!(true))
            .expect("enable tvmaze");
        wait_until(|| has_provider(&handle, "tvmaze")).await;

        store.reset(def("providers.tvmaze.enabled"));
        wait_until(|| !has_provider(&handle, "tvmaze")).await;
    }

    #[tokio::test]
    async fn rejected_key_at_boot_does_not_block_unrelated_provider_toggle() {
        let mut config = Config::default();
        config
            .providers
            .set_provider_key("tmdb", Some("boot-bad-key".to_owned()));
        let store = store_with(config);
        let validator = ScriptedValidator::new(|_, key| {
            if key == "boot-bad-key" {
                CredentialCheck::Invalid {
                    detail: "rejected".to_owned(),
                }
            } else {
                CredentialCheck::Valid
            }
        });
        let state = Arc::new(ProviderCredentialState::default());
        let runtime = ProviderGatewayRuntime::boot(&store, validator.clone(), state).await;
        let handle = runtime.gateway_handle();
        assert!(!has_provider(&handle, "tmdb"));

        let calls_before = validator.calls().len();
        store
            .set(def("providers.tvmaze.enabled"), &json!(true))
            .expect("enable tvmaze");
        wait_until(|| has_provider(&handle, "tvmaze")).await;
        assert!(!has_provider(&handle, "tmdb"));
        assert_eq!(
            validator.calls().len(),
            calls_before,
            "the rejected key must not be revalidated for an unrelated toggle"
        );
    }

    #[tokio::test]
    async fn settings_key_save_validates_once_across_persist_and_rebuild() {
        let db = crate::test_support::test_db().await;
        let store = store_with(Config::default());
        let validator = validator_accepting_all();
        let state = Arc::new(ProviderCredentialState::default());
        let runtime = ProviderGatewayRuntime::boot(&store, validator.clone(), state.clone()).await;
        let handle = runtime.gateway_handle();
        let settings = crate::services::SettingsService::new(store.clone())
            .with_write_actor(db.handle.clone())
            .with_credential_validator(validator.clone())
            .with_credential_state(state);

        settings
            .set("providers.tmdb.key", json!("tmdb-new-key"))
            .await
            .expect("save provider key");
        wait_until(|| has_provider(&handle, "tmdb")).await;

        let calls = validator.calls();
        let saves = calls
            .iter()
            .filter(|(provider, key)| {
                *provider == ProviderCredential::Tmdb && key == "tmdb-new-key"
            })
            .count();
        assert_eq!(saves, 1, "one key save must validate once");
    }

    async fn snapshot_with_state(
        store: &Arc<ConfigStore>,
        state: Arc<ProviderCredentialState>,
    ) -> crate::services::SettingsSnapshot {
        crate::services::SettingsService::new(store.clone())
            .with_credential_state(state)
            .get_all()
            .await
    }

    fn provider_key_entry(
        snapshot: &crate::services::SettingsSnapshot,
    ) -> &crate::services::EditableSettingInfo {
        snapshot
            .editable
            .iter()
            .find(|entry| entry.key == "providers.tmdb.key")
            .expect("provider key entry")
    }

    #[tokio::test]
    async fn boot_rejected_key_reports_rejected_status() {
        let mut config = Config::default();
        config
            .providers
            .set_provider_key("tmdb", Some("bad-boot-key".to_owned()));
        let store = store_with(config);
        let validator = ScriptedValidator::new(|_, _| CredentialCheck::Invalid {
            detail: "provider said secret bad-boot-key is invalid".to_owned(),
        });
        let state = Arc::new(ProviderCredentialState::default());
        let runtime = ProviderGatewayRuntime::boot(&store, validator, state.clone()).await;
        assert!(!has_provider(&runtime.gateway_handle(), "tmdb"));

        let snapshot = snapshot_with_state(&store, state).await;
        let entry = provider_key_entry(&snapshot);
        assert_eq!(
            entry.credential_status,
            Some(CredentialDisposition::Rejected)
        );
        assert!(entry.value.as_str() == Some("bad-boot-key"));
        assert!(!snapshot.provider_gateway_pending);
        assert_eq!(snapshot.provider_gateway_error, None);
    }

    #[tokio::test]
    async fn unverified_key_save_reports_unverified_status() {
        let db = crate::test_support::test_db().await;
        let store = store_with(Config::default());
        let validator = ScriptedValidator::new(|_, key| {
            if key == "soft-key" {
                CredentialCheck::Unverified
            } else {
                CredentialCheck::Valid
            }
        });
        let state = Arc::new(ProviderCredentialState::default());
        let runtime = ProviderGatewayRuntime::boot(&store, validator.clone(), state.clone()).await;
        let handle = runtime.gateway_handle();
        let settings = crate::services::SettingsService::new(store.clone())
            .with_write_actor(db.handle.clone())
            .with_credential_validator(validator)
            .with_credential_state(state.clone());

        settings
            .set("providers.tmdb.key", json!("soft-key"))
            .await
            .expect("unverified key saves");
        wait_until(|| has_provider(&handle, "tmdb")).await;
        let snapshot = snapshot_with_state(&store, state).await;
        assert_eq!(
            provider_key_entry(&snapshot).credential_status,
            Some(CredentialDisposition::Unverified)
        );
    }

    #[tokio::test]
    async fn rebuild_rejection_surfaces_error_and_keeps_gateway() {
        let mut config = Config::default();
        config
            .providers
            .set_provider_key("tmdb", Some("bad-key".to_owned()));
        config.providers.set_provider_enabled("tmdb", false);
        let store = store_with(config);
        let validator = ScriptedValidator::new(|_, _| CredentialCheck::Invalid {
            detail: "provider rejected bad-key".to_owned(),
        });
        let state = Arc::new(ProviderCredentialState::default());
        let runtime = ProviderGatewayRuntime::boot(&store, validator, state.clone()).await;
        let handle = runtime.gateway_handle();
        assert!(!has_provider(&handle, "tmdb"));

        store
            .set(def("providers.tmdb.enabled"), &json!(true))
            .expect("enable provider");
        wait_until(|| {
            let status = state.gateway_status();
            !status.pending && status.error.is_some()
        })
        .await;

        assert!(!has_provider(&handle, "tmdb"));
        let snapshot = snapshot_with_state(&store, state).await;
        assert_eq!(
            provider_key_entry(&snapshot).credential_status,
            Some(CredentialDisposition::Rejected)
        );
        assert!(!snapshot.provider_gateway_pending);
        let error = snapshot
            .provider_gateway_error
            .expect("rebuild rejection must surface to the settings response");
        assert!(error.contains("tmdb"));
        assert!(error.contains("omitted"));
        assert!(
            !error.contains("bad-key") && !error.contains("provider rejected"),
            "the error surface must not echo credential or provider detail: {error}"
        );
    }

    #[tokio::test]
    async fn reset_to_invalid_file_key_surfaces_rejection_and_omits_provider() {
        let db = crate::test_support::test_db().await;
        let mut config = Config::default();
        config
            .providers
            .set_provider_key("tmdb", Some("bad-file-key".to_owned()));
        let store = store_with(config);
        let validator = ScriptedValidator::new(|_, key| {
            if key == "good-db-key" {
                CredentialCheck::Valid
            } else {
                CredentialCheck::Invalid {
                    detail: "file key rejected".to_owned(),
                }
            }
        });
        let state = Arc::new(ProviderCredentialState::default());
        let runtime = ProviderGatewayRuntime::boot(&store, validator.clone(), state.clone()).await;
        let handle = runtime.gateway_handle();
        assert!(!has_provider(&handle, "tmdb"));
        let settings = crate::services::SettingsService::new(store.clone())
            .with_write_actor(db.handle.clone())
            .with_credential_validator(validator)
            .with_credential_state(state.clone());

        settings
            .set("providers.tmdb.key", json!("good-db-key"))
            .await
            .expect("valid key saves");
        wait_until(|| has_provider(&handle, "tmdb")).await;
        let working = handle.snapshot();

        settings
            .reset("providers.tmdb.key")
            .await
            .expect("reset restores file key");
        wait_until(|| {
            let status = state.gateway_status();
            !status.pending && status.error.is_some()
        })
        .await;

        assert!(
            !Arc::ptr_eq(&working, &handle.snapshot()),
            "a rejected reset swaps in a gateway without the rejected provider"
        );
        assert!(
            !has_provider(&handle, "tmdb"),
            "the old working key must not remain active after reset to an invalid key"
        );
        let snapshot = snapshot_with_state(&store, state).await;
        assert_eq!(
            provider_key_entry(&snapshot).credential_status,
            Some(CredentialDisposition::Rejected)
        );
        assert!(!snapshot.provider_gateway_pending);
        assert!(
            snapshot
                .provider_gateway_error
                .as_deref()
                .is_some_and(|error| error.contains("tmdb") && error.contains("omitted"))
        );
    }

    struct GatedValidator {
        entered: tokio::sync::mpsc::UnboundedSender<()>,
        release: tokio::sync::Semaphore,
        calls: Mutex<Vec<(ProviderCredential, String)>>,
    }

    #[async_trait::async_trait]
    impl ProviderCredentialValidator for GatedValidator {
        async fn validate(&self, provider: ProviderCredential, key: &str) -> CredentialCheck {
            self.calls
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .push((provider, key.to_owned()));
            if key == "slow-key" {
                let _ = self.entered.send(());
                let permit = self.release.acquire().await.expect("semaphore stays open");
                permit.forget();
            }
            CredentialCheck::Valid
        }
    }

    #[tokio::test]
    async fn rapid_provider_changes_converge_on_latest_config() {
        let store = store_with(Config::default());
        let (entered_tx, mut entered_rx) = tokio::sync::mpsc::unbounded_channel();
        let validator = Arc::new(GatedValidator {
            entered: entered_tx,
            release: tokio::sync::Semaphore::new(0),
            calls: Mutex::new(Vec::new()),
        });
        let runtime = ProviderGatewayRuntime::boot(
            &store,
            validator.clone(),
            Arc::new(ProviderCredentialState::default()),
        )
        .await;
        let handle = runtime.gateway_handle();
        let before = handle.snapshot();
        assert!(!has_provider(&handle, "tmdb"));

        store
            .set(def("providers.tmdb.key"), &json!("slow-key"))
            .expect("queue first provider key change");
        tokio::time::timeout(Duration::from_secs(3), entered_rx.recv())
            .await
            .expect("first rebuild reaches validation")
            .expect("validator still alive");

        store
            .set(def("providers.tmdb.enabled"), &json!(false))
            .expect("disable tmdb before first rebuild finishes");
        validator.release.add_permits(1);

        wait_until(|| !Arc::ptr_eq(&before, &handle.snapshot())).await;
        assert!(
            !has_provider(&handle, "tmdb"),
            "the stale in-flight rebuild must not resurrect a disabled provider"
        );
        assert_eq!(
            validator
                .calls
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .iter()
                .filter(|(_, key)| key == "slow-key")
                .count(),
            1,
            "only the in-flight validation runs for the superseded key"
        );
    }
}
