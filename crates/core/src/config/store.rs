//! Runtime config store — the DB-override layer of the configuration system.
//!
//! Holds the effective [`Config`] behind an `RwLock` plus the provenance
//! snapshots needed to answer "where does this value come from?". Services
//! hold an `Arc<ConfigStore>` and read values at the moment of use, so hot
//! settings apply immediately without a restart.
//!
//! The lock is a std `RwLock` and is never held across an await — reads are
//! tiny JSON extractions.

use crate::config::{Config, ConfigError, EDITABLE_SETTINGS, SettingDef, find_setting_def};
use mariner_db::models::app_setting::AppSetting;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Arc, RwLock};

/// Adapter exposing the config store's hot `u32` overrides to the media
/// layer, so `mariner-media` needs no knowledge of the store.
pub struct TrickplayConfigOverrides {
    store: Arc<ConfigStore>,
}

impl TrickplayConfigOverrides {
    /// Wrap a config store as a trickplay override source.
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

/// Where the effective value of a setting came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// No file value, no env var, no DB override — the built-in default.
    Default,
    /// Set in `mariner.toml` (or the explicit config file).
    File,
    /// Set via a `MARINER_*` environment variable.
    Env,
    /// Overridden at runtime via the admin settings API.
    Db,
}

/// The hot side-effect hook: runs after a hot setting is applied. Today only
/// the binary's tracing reload uses it (keeps subscriber types out of
/// core).
type ApplyHook = dyn Fn(&SettingDef, &Value) + Send + Sync;

/// Runtime-editable configuration with provenance and hot/restart semantics.
#[derive(Clone)]
pub struct ConfigStore {
    /// Effective config: defaults + file + env + DB overrides.
    inner: Arc<RwLock<Config>>,
    /// Defaults + file + env — before the DB layer (provenance baseline).
    base: Arc<Config>,
    /// Built-in defaults (provenance baseline).
    defaults: Arc<Config>,
    /// Persisted overrides by key.
    db_overrides: Arc<RwLock<HashMap<String, AppSetting>>>,
    /// Side-effect hook for hot settings (today: the tracing reload for
    /// `log_level`). Injected by the binary crate — keeps tracing-subscriber
    /// types out of core.
    on_apply: Arc<RwLock<Option<Arc<ApplyHook>>>>,
}

impl std::fmt::Debug for ConfigStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConfigStore")
            .field("inner", &self.inner)
            .field("base", &self.base)
            .field("defaults", &self.defaults)
            .field("db_overrides", &self.db_overrides)
            .field("on_apply", &"<hook>")
            .finish()
    }
}

/// Recover a poisoned read lock. A poisoned lock means some thread panicked
/// while holding it — the value itself is still intact (`into_inner`), so we
/// log loudly and continue instead of panicking the request thread.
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
    /// Build the store from the fully-resolved config.
    ///
    /// `config` is the effective config (DB overrides already applied);
    /// `base` is config before the DB layer; `defaults` is `Config::default`.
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
            on_apply: Arc::new(RwLock::new(None)),
        }
    }

    /// The effective config — a snapshot for construction-time copies.
    pub fn effective(&self) -> Config {
        read_lock(&self.inner).clone()
    }

    /// The current JSON value of an editable setting.
    pub fn get(&self, def: &SettingDef) -> Value {
        read_lock(&self.inner).get_setting(def)
    }

    /// Set an editable setting: validate → apply in memory → record the
    /// override → run the hot side-effect hook.
    ///
    /// The caller persists the DB row; this only mutates the in-memory state
    /// and fires the hook (the settings service does both).
    pub fn set(&self, def: &SettingDef, value: &Value) -> Result<(), ConfigError> {
        write_lock(&self.inner).set_setting(def, value)?;
        write_lock(&self.db_overrides).insert(
            def.key.to_owned(),
            AppSetting {
                key: def.key.to_owned(),
                value: value.to_string(),
                // Propagate a clock failure rather than writing a silent
                // epoch-0 "last updated 1970" row (the settings service
                // propagates the same error before this point).
                updated_at: crate::util::now_secs().map_err(|e| {
                    ConfigError::InvalidConfig(format!(
                        "system clock unavailable while applying setting: {e}"
                    ))
                })?,
            },
        );
        if let Some(hook) = read_lock(&self.on_apply).clone() {
            hook(def, value);
        }
        Ok(())
    }

    /// Remove a DB override and restore the file/env/default value.
    pub fn reset(&self, def: &SettingDef) {
        let mut overrides = write_lock(&self.db_overrides);
        overrides.remove(def.key);
        // Rebuild the effective config from base + the remaining overrides.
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
        *write_lock(&self.inner) = config;
        // Fire the hot side-effect hook with the restored value — a reset
        // must re-apply at the injection point exactly like a set (e.g. the
        // log-level tracing reload), or the store and the runtime diverge.
        if let Some(hook) = read_lock(&self.on_apply).clone() {
            hook(def, &self.get(def));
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

    /// Register the hot side-effect hook (called once from the binary crate).
    pub fn set_on_apply(&self, hook: Arc<ApplyHook>) {
        *write_lock(&self.on_apply) = Some(hook);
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
        // source checks the setting's env var; hold the lock and clear the
        // relevant vars so a concurrent config test can't pollute this read
        // (Env has priority over File/Default in the provenance order).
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
        // A valid set lands in the effective config + override map.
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
    fn set_fires_on_apply_hook() {
        let store = store_from(Config::default());
        let fired = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let fired2 = fired.clone();
        store.set_on_apply(Arc::new(move |_def, _value| {
            fired2.store(true, std::sync::atomic::Ordering::Relaxed);
        }));
        store
            .set(def("server.name"), &serde_json::json!("Box"))
            .expect("set");
        assert!(fired.load(std::sync::atomic::Ordering::Relaxed));
    }

    #[test]
    fn reset_fires_on_apply_hook_with_the_restored_value() {
        let store = store_from(Config::default());
        // A non-hot-looking path: capture every (def, value) the hook sees.
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen2 = seen.clone();
        store.set_on_apply(Arc::new(move |def, value| {
            seen2.lock().unwrap().push((def.key, value.clone()));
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
    }
}
