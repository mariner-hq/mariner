//! Hot provider configuration: validates changed credentials and swaps the
//! enrichment gateway without rebuilding the rest of the service.

use super::metadata::{GatewayKeys, build_gateway_with_keys};
use crate::config::{Config, SettingDef};
use crate::config_store::ConfigStore;
use crate::services::{
    CredentialCheck, GatewayHandle, ProviderCredential, ProviderCredentialValidator,
};
use mariner_providers::ProviderPacerRegistry;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};

/// The editable settings whose changes rebuild the provider gateway.
pub(crate) fn is_provider_config_key(key: &str) -> bool {
    matches!(
        key,
        "providers.tmdb.key"
            | "providers.tmdb.enabled"
            | "providers.tvdb.key"
            | "providers.tvdb.enabled"
            | "providers.tvmaze.enabled"
    )
}

fn provider_name(provider: ProviderCredential) -> &'static str {
    match provider {
        ProviderCredential::Tmdb => "tmdb",
        ProviderCredential::Tvdb => "tvdb",
    }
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
) -> Result<(), ()> {
    match validator.validate(provider, key).await {
        CredentialCheck::Valid => Ok(()),
        CredentialCheck::Unverified { detail } => {
            tracing::warn!(
                provider = provider.as_str(),
                detail = %detail,
                "provider credential could not be verified; accepting provisionally"
            );
            Ok(())
        }
        CredentialCheck::Invalid { .. } => {
            // Never log provider-supplied detail here: it could echo request input.
            tracing::warn!(provider = provider.as_str(), "provider credential rejected");
            Err(())
        }
    }
}

#[derive(Clone)]
pub struct ProviderGatewayRuntime {
    store: Weak<ConfigStore>,
    handle: GatewayHandle,
    pacers: ProviderPacerRegistry,
    validator: Arc<dyn ProviderCredentialValidator>,
    rebuild_lock: Arc<tokio::sync::Mutex<()>>,
    generation: Arc<AtomicU64>,
    accepted: Arc<Mutex<HashMap<ProviderCredential, String>>>,
}

impl ProviderGatewayRuntime {
    /// Validate the configured provider keys, build the initial gateway, and
    /// register the hot-config hooks against `store` via a weak reference.
    pub async fn boot(
        store: &Arc<ConfigStore>,
        validator: Arc<dyn ProviderCredentialValidator>,
    ) -> Self {
        let config = store.effective();
        let mut accepted = HashMap::new();
        let mut keys = GatewayKeys::default();

        for provider in ProviderCredential::ALL {
            let name = provider_name(provider);
            if !config.providers.provider_enabled(name) {
                continue;
            }
            let Some(key) = config.providers.enabled_key(name) else {
                continue;
            };
            match check_credential(provider, &key, validator.as_ref()).await {
                Ok(()) => {
                    accepted.insert(provider, key.clone());
                    set_key(&mut keys, provider, Some(key));
                }
                Err(()) => {
                    tracing::warn!(
                        provider = provider.as_str(),
                        "provider key rejected at startup — provider omitted"
                    );
                }
            }
        }

        let pacers = ProviderPacerRegistry::new();
        let gateway = build_gateway_with_keys(&config, &keys, pacers.clone());
        let runtime = Self {
            store: Arc::downgrade(store),
            handle: GatewayHandle::new(gateway),
            pacers,
            validator,
            rebuild_lock: Arc::new(tokio::sync::Mutex::new(())),
            generation: Arc::new(AtomicU64::new(0)),
            accepted: Arc::new(Mutex::new(accepted)),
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
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            tracing::warn!("provider config changed outside a Tokio runtime; gateway not rebuilt");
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
            return;
        };
        let config = store.effective();
        let (keys, next_accepted) = match self.prepare_keys(&config).await {
            Ok(prepared) => prepared,
            Err(()) => {
                if self.generation.load(Ordering::SeqCst) == sequence {
                    tracing::warn!(
                        "provider gateway rebuild rejected; keeping the working gateway"
                    );
                }
                return;
            }
        };
        if self.generation.load(Ordering::SeqCst) != sequence {
            return;
        }
        let gateway = build_gateway_with_keys(&config, &keys, self.pacers.clone());
        if self.generation.load(Ordering::SeqCst) != sequence {
            return;
        }
        *self
            .accepted
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = next_accepted;
        self.handle.replace(gateway);
        tracing::info!("provider gateway rebuilt from updated config");
    }

    async fn prepare_keys(
        &self,
        config: &Config,
    ) -> Result<(GatewayKeys, HashMap<ProviderCredential, String>), ()> {
        let mut next_accepted = self
            .accepted
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        let mut keys = GatewayKeys::default();

        for provider in ProviderCredential::ALL {
            let name = provider_name(provider);
            if !config.providers.provider_enabled(name) {
                if config.providers.provider_key(name).is_none() {
                    next_accepted.remove(&provider);
                }
                continue;
            }
            let Some(key) = config.providers.enabled_key(name) else {
                next_accepted.remove(&provider);
                continue;
            };
            if next_accepted.get(&provider) != Some(&key) {
                check_credential(provider, &key, self.validator.as_ref()).await?;
                next_accepted.insert(provider, key.clone());
            }
            set_key(&mut keys, provider, Some(key));
        }
        Ok((keys, next_accepted))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::LibraryType;
    use crate::config::find_setting_def;
    use serde_json::json;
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
        let runtime = ProviderGatewayRuntime::boot(&store, validator.clone()).await;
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
    async fn invalid_key_keeps_working_gateway() {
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
        let runtime = ProviderGatewayRuntime::boot(&store, validator.clone()).await;
        let handle = runtime.gateway_handle();
        assert!(has_provider(&handle, "tmdb"));
        let working = handle.snapshot();

        store
            .set(def("providers.tmdb.key"), &json!("bad-key"))
            .expect("set invalid provider key");

        wait_until(|| {
            validator
                .calls()
                .iter()
                .any(|(provider, key)| *provider == ProviderCredential::Tmdb && key == "bad-key")
        })
        .await;
        let _guard = runtime.rebuild_lock.lock().await;
        assert!(
            Arc::ptr_eq(&working, &handle.snapshot()),
            "an invalid key must not replace the working gateway"
        );
        assert!(has_provider(&handle, "tmdb"));
    }

    #[tokio::test]
    async fn transient_validation_failure_is_accepted() {
        let store = store_with(Config::default());
        let validator = ScriptedValidator::new(|_, key| {
            if key == "new-key" {
                CredentialCheck::Unverified {
                    detail: "provider timeout".to_owned(),
                }
            } else {
                CredentialCheck::Valid
            }
        });
        let runtime = ProviderGatewayRuntime::boot(&store, validator).await;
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
        let runtime = ProviderGatewayRuntime::boot(&store, validator).await;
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
        let runtime = ProviderGatewayRuntime::boot(&store, validator).await;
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
        let runtime = ProviderGatewayRuntime::boot(&store, validator).await;
        let handle = runtime.gateway_handle();

        store
            .set(def("providers.tvmaze.enabled"), &json!(true))
            .expect("enable tvmaze");
        wait_until(|| has_provider(&handle, "tvmaze")).await;

        store.reset(def("providers.tvmaze.enabled"));
        wait_until(|| !has_provider(&handle, "tvmaze")).await;
    }
}
