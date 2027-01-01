//! Runtime config store — the DB-override layer of the configuration system.
//!
//! Services hold an `Arc<ConfigStore>` and read a value at the moment of use, so
//! a hot setting applies without a restart. The std `RwLock` is never held across
//! an await; reads are tiny JSON extractions.

use crate::config::{Config, ConfigError, EDITABLE_SETTINGS, SettingDef, find_setting_def};
use mariner_db::models::app_setting::AppSetting;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Arc, RwLock};

/// Adapter exposing the store's hot `u32` overrides to the media layer.
pub struct TrickplayConfigOverrides {
    store: Arc<ConfigStore>,
}

impl TrickplayConfigOverrides {
    pub fn new(store: Arc<ConfigStore>) -> Self {
        Self { store }
    }
}

impl mariner_media::trickplay::TrickplayOverrideSource for TrickplayConfigOverrides {
    fn get_u32(&self, key: &str) -> Option<u32> {
        let def = find_setting_def(key)?;
        self.store.get(def).as_u64().map(|v| v as u32)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Default,
    File,
    Env,
    Db,
}

pub type ApplyHook = dyn Fn(&SettingDef, &Value) + Send + Sync;

/// Runtime-editable configuration with provenance and hot/restart semantics.
#[derive(Clone)]
pub struct ConfigStore {
    inner: Arc<RwLock<Config>>,
    /// Defaults + file + env — before the DB layer (provenance baseline).
    base: Arc<Config>,
    defaults: Arc<Config>,
    db_overrides: Arc<RwLock<HashMap<String, AppSetting>>>,
    /// Hot-setting hooks, injected by the binary so tracing types stay out of core.
    on_apply: Arc<RwLock<Vec<Arc<ApplyHook>>>>,
}

impl std::fmt::Debug for ConfigStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConfigStore")
            .field("inner", &self.inner)
            .field("base", &self.base)
            .field("defaults", &self.defaults)
            .field("db_overrides", &self.db_overrides)
            .field("on_apply", &"<hooks>")
            .finish()
    }
}

/// Recover a poisoned read lock: the value is still intact, so log and continue
/// instead of panicking the request thread.
fn read_lock<T>(lock: &RwLock<T>) -> std::sync::RwLockReadGuard<'_, T> {
    lock.read().unwrap_or_else(|poisoned| {
        tracing::error!("config store read lock poisoned — recovering");
        poisoned.into_inner()
    })
}

/// Recover a poisoned write lock — same rationale as [`read_lock`].
fn write_lock<T>(lock: &RwLock<T>) -> std::sync::RwLockWriteGuard<'_, T> {
    lock.write().unwrap_or_else(|poisoned| {
        tracing::error!("config store write lock poisoned — recovering");
        poisoned.into_inner()
    })
}

impl ConfigStore {
    /// Build the store from the fully-resolved config: `config` is effective (DB
    /// overrides applied), `base` is pre-DB, `defaults` is `Config::default`.
    pub fn new(
        config: Config,
        base: Config,
        defaults: Config,
        db_overrides: HashMap<String, AppSetting>,
    ) -> Self {
        Self {
            inner: Arc::new(RwLock::new(config)),
            base: Arc::new(base),
            defaults: Arc::new(defaults),
            db_overrides: Arc::new(RwLock::new(db_overrides)),
            on_apply: Arc::new(RwLock::new(Vec::new())),
        }
    }

    pub fn effective(&self) -> Config {
        read_lock(&self.inner).clone()
    }

    /// Frequent playback renewals only need the live interval.
    pub fn playback_grant_renewal_seconds(&self) -> u64 {
        read_lock(&self.inner)
            .streaming
            .playback_grant_renewal_seconds
    }

    pub fn get(&self, def: &SettingDef) -> Value {
        read_lock(&self.inner).get_setting(def)
    }

    /// Set an editable setting: validate → apply in memory → record the override →
    /// run the hot hook. The caller persists the DB row.
    pub fn set(&self, def: &SettingDef, value: &Value) -> Result<(), ConfigError> {
        write_lock(&self.inner).set_setting(def, value)?;
        write_lock(&self.db_overrides).insert(
            def.key.to_owned(),
            AppSetting {
                key: def.key.to_owned(),
                value: value.to_string(),
                // Propagate a clock failure rather than writing a silent epoch-0 row.
                updated_at: crate::util::now_secs().map_err(|e| {
                    ConfigError::InvalidConfig(format!(
                        "system clock unavailable while applying setting: {e}"
                    ))
                })?,
            },
        );
        for hook in read_lock(&self.on_apply).clone() {
            hook(def, value);
        }
        Ok(())
    }

    pub fn reset(&self, def: &SettingDef) {
        let config = {
            let mut overrides = write_lock(&self.db_overrides);
            overrides.remove(def.key);
            let mut config = self.base.as_ref().clone();
            for (key, setting) in overrides.iter() {
                if let Some(d) = find_setting_def(key) {
                    match serde_json::from_str::<Value>(&setting.value) {
                        Ok(v) => {
                            if let Err(e) = config.set_setting(d, &v) {
                                tracing::warn!(setting = key, error = %e, "stored override rejected during reset rebuild");
                            }
                        }
                        Err(e) => {
                            tracing::warn!(setting = key, error = %e, "stored override is corrupt JSON — skipped");
                        }
                    }
                }
            }
            config
        };
        *write_lock(&self.inner) = config;
        // Fire hooks with the restored value: a reset must re-apply at the injection
        // point exactly like a set, or the store and the runtime diverge.
        let value = self.get(def);
        for hook in read_lock(&self.on_apply).clone() {
            hook(def, &value);
        }
    }

    /// Where the effective value comes from: DB > env > file > default.
    pub fn source(&self, def: &SettingDef) -> Source {
        if read_lock(&self.db_overrides).contains_key(def.key) {
            return Source::Db;
        }
        if let Some(env) = def.env_var
            && std::env::var(env).is_ok()
        {
            return Source::Env;
        }
        if self.base.get_setting(def) != self.defaults.get_setting(def) {
            return Source::File;
        }
        Source::Default
    }

    /// Register a hot side-effect hook (called once per subscriber at boot).
    /// Hooks run in registration order synchronously after the store updates.
    pub fn add_on_apply(&self, hook: Arc<ApplyHook>) {
        write_lock(&self.on_apply).push(hook);
    }

    /// All editable definitions, in registry order.
    pub fn defs(&self) -> &'static [SettingDef] {
        EDITABLE_SETTINGS
    }

    /// The persisted overrides map (for settings-list responses).
    pub fn overrides(&self) -> HashMap<String, AppSetting> {
        read_lock(&self.db_overrides).clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn def(key: &str) -> &'static SettingDef {
        find_setting_def(key).expect("known key")
    }

    fn store_from(base: Config) -> ConfigStore {
        ConfigStore::new(base.clone(), base, Config::default(), HashMap::new())
    }

    #[test]
    fn source_is_default_when_nothing_set() {
        // Hold the lock and clear the setting's env var so a concurrent config test
        // can't pollute this read (Env outranks File/Default).
        let _guard = crate::config::ENV_LOCK.lock().unwrap();
        // SAFETY: ENV_LOCK is held for this test and serializes env access;
        // no other test reads or writes these variables concurrently.
        unsafe {
            std::env::remove_var("MARINER_SERVER__NAME");
            std::env::remove_var("MARINER_HARDWARE__ENABLED");
        }
        let store = store_from(Config::default());
        assert_eq!(store.source(def("server.name")), Source::Default);
    }

    #[test]
    fn source_is_file_when_base_differs_from_default() {
        let _guard = crate::config::ENV_LOCK.lock().unwrap();
        // Clear the env var for the key under test so the passive env read in
        // source can't report a concurrent test's value as Env over File.
        // SAFETY: ENV_LOCK is held for this test and serializes env access;
        // no other test reads or writes these variables concurrently.
        unsafe {
            std::env::remove_var("MARINER_LOGGING__FORMAT");
        }
        let mut config = Config::default();
        config.logging.format = crate::config::LogFormat::Json;
        let store = store_from(config);
        assert_eq!(store.source(def("logging.format")), Source::File);
        assert_eq!(store.source(def("server.name")), Source::Default);
    }

    #[test]
    fn source_is_env_when_env_var_set() {
        let _guard = crate::config::ENV_LOCK.lock().unwrap();
        // SAFETY: ENV_LOCK is held for this test and serializes env access;
        // no other test reads or writes these variables concurrently.
        unsafe {
            std::env::set_var("MARINER_SERVER__NAME", "Env Box");
        }
        // Base must be a full Config::load so the env layer is applied.
        let base = crate::config::Config::load(None).expect("load");
        let store = store_from(base);
        assert_eq!(store.source(def("server.name")), Source::Env);
        assert_eq!(store.get(def("server.name")), serde_json::json!("Env Box"));
        // SAFETY: ENV_LOCK is held for this test and serializes env access;
        // no other test reads or writes these variables concurrently.
        unsafe {
            std::env::remove_var("MARINER_SERVER__NAME");
        }
    }

    #[test]
    fn db_beats_env_in_source_and_effective_value() {
        let _guard = crate::config::ENV_LOCK.lock().unwrap();
        // SAFETY: ENV_LOCK is held for this test and serializes env access;
        // no other test reads or writes these variables concurrently.
        unsafe {
            std::env::set_var("MARINER_SERVER__NAME", "Env Box");
        }
        let base = crate::config::Config::load(None).expect("load");
        let store = store_from(base);
        store
            .set(def("server.name"), &serde_json::json!("Db Box"))
            .expect("set");
        assert_eq!(store.source(def("server.name")), Source::Db);
        assert_eq!(store.get(def("server.name")), serde_json::json!("Db Box"));
        // SAFETY: ENV_LOCK is held for this test and serializes env access;
        // no other test reads or writes these variables concurrently.
        unsafe {
            std::env::remove_var("MARINER_SERVER__NAME");
        }
    }

    #[test]
    fn reset_restores_file_value() {
        let _guard = crate::config::ENV_LOCK.lock().unwrap();
        // SAFETY: ENV_LOCK is held for this test and serializes env access;
        // no other test reads or writes these variables concurrently.
        unsafe {
            std::env::remove_var("MARINER_SERVER__NAME");
        }
        let mut base = Config::default();
        base.server.name = "From File".to_owned();
        let store = ConfigStore::new(base.clone(), base, Config::default(), HashMap::new());
        store
            .set(def("server.name"), &serde_json::json!("Overridden"))
            .expect("set");
        assert_eq!(store.source(def("server.name")), Source::Db);
        store.reset(def("server.name"));
        assert_eq!(store.source(def("server.name")), Source::File);
        assert_eq!(
            store.get(def("server.name")),
            serde_json::json!("From File")
        );
    }

    #[test]
    fn set_validates_and_rejects_bad_values() {
        let store = store_from(Config::default());
        assert!(
            store
                .set(def("server.name"), &serde_json::json!("  "))
                .is_err()
        );
        assert!(
            store
                .set(
                    def("activity_feed.retention_days"),
                    &serde_json::json!(9999)
                )
                .is_err()
        );
        assert!(
            store
                .set(def("trickplay.jpeg_quality"), &serde_json::json!(1))
                .is_err()
        );
        assert!(
            store
                .set(def("log_level"), &serde_json::json!("loud"))
                .is_err()
        );
        store
            .set(def("downloads.ttl_seconds"), &serde_json::json!(0))
            .expect("0 disables cleanup");
        assert_eq!(
            store.get(def("downloads.ttl_seconds")),
            serde_json::json!(0)
        );
        assert!(store.overrides().contains_key("downloads.ttl_seconds"));
    }

    #[test]
    fn set_fires_every_on_apply_hook() {
        let store = store_from(Config::default());
        let fired = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let fired_again = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let f1 = fired.clone();
        let f2 = fired_again.clone();
        store.add_on_apply(Arc::new(move |_def, _value| {
            f1.store(true, std::sync::atomic::Ordering::Relaxed);
        }));
        store.add_on_apply(Arc::new(move |_def, _value| {
            f2.store(true, std::sync::atomic::Ordering::Relaxed);
        }));
        store
            .set(def("server.name"), &serde_json::json!("Box"))
            .expect("set");
        assert!(fired.load(std::sync::atomic::Ordering::Relaxed));
        assert!(fired_again.load(std::sync::atomic::Ordering::Relaxed));
    }

    #[test]
    fn reset_fires_every_on_apply_hook_with_the_restored_value() {
        let store = store_from(Config::default());
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen_second = Arc::new(std::sync::Mutex::new(Vec::new()));
        let s1 = seen.clone();
        let s2 = seen_second.clone();
        store.add_on_apply(Arc::new(move |def, value| {
            s1.lock().unwrap().push((def.key, value.clone()));
        }));
        store.add_on_apply(Arc::new(move |def, value| {
            s2.lock().unwrap().push((def.key, value.clone()));
        }));
        store
            .set(def("server.name"), &serde_json::json!("Overridden"))
            .expect("set");
        store.reset(def("server.name"));
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 2, "set and reset both fire the hook");
        assert_eq!(seen[1].0, "server.name");
        assert_eq!(
            seen[1].1,
            serde_json::json!("Mariner"),
            "reset fires with the restored default"
        );
        let seen_second = seen_second.lock().unwrap();
        assert_eq!(
            seen_second.len(),
            2,
            "the second hook also fires on set and reset"
        );
        assert_eq!(seen_second[1].1, serde_json::json!("Mariner"));
    }

    #[test]
    fn hooks_hold_weak_store_references_without_keeping_it_alive() {
        let store = Arc::new(store_from(Config::default()));
        let weak = Arc::downgrade(&store);
        let weak_for_hook = weak.clone();
        store.add_on_apply(Arc::new(move |_def, _value| {
            assert!(
                weak_for_hook.upgrade().is_some(),
                "store alive during apply"
            );
        }));
        store
            .set(def("server.name"), &serde_json::json!("Box"))
            .expect("set");
        drop(store);
        assert!(
            weak.upgrade().is_none(),
            "hook registration must not form a reference cycle"
        );
    }
}
