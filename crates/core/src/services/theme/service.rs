//! DB-backed catalog and viewer resolution.

use super::{
    boot::render_boot_script, default_theme_id, parse_manifest, ResolvedTheme, ThemeError,
    ThemeRegistry, ThemeSource, ThemeSummary,
};
use crate::profile::ProfileKind;
use crate::{Profile, ProfileId, UserId};
use mariner_db::models::profile;
use mariner_db::models::theme as theme_model;
use mariner_db::write_actor::WriteActorHandle;
use sqlx::SqlitePool;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, OnceLock};
use tokio::sync::Mutex;
use tracing::warn;

/// Persona presets: `profile.kind` maps to a built-in package when the viewer
/// has no explicit selection.
fn persona_preset(kind: Option<ProfileKind>) -> Option<&'static str> {
    match kind {
        Some(ProfileKind::Kid) => Some("kid"),
        Some(ProfileKind::Grandparent) => Some("grandparent"),
        Some(ProfileKind::Standard) | None => None,
    }
}

/// Stable cache key for the persona variant of a package. An anonymous viewer
/// gets the same policy as a standard profile, so both share a slot.
fn kind_key(kind: Option<ProfileKind>) -> &'static str {
    persona_preset(kind).unwrap_or("standard")
}

/// One cached boot script. `generation` is part of the key so a script
/// rendered from a pre-invalidation registry can never be served after a
/// mutation; the stale entry simply becomes unreachable.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct BootScriptKey {
    theme_id: String,
    kind: &'static str,
    engine_enabled: bool,
    generation: u64,
}

/// Persona variants the boot payload can embed: standard (also anonymous),
/// kid, grandparent.
const KIND_SLOTS: usize = 3;

/// Bounded script cache: every package × every persona variant. The engine
/// state is part of the key defensively, but the kill switch invalidates the
/// cache, so at most one state is live per generation; the cap still holds if
/// an out-of-band write introduces the other.
fn script_limit(packages: usize) -> usize {
    packages.max(1) * KIND_SLOTS
}

/// Shared, single-flight catalog + rendered-script cache.
struct ThemeCache {
    /// Bumped by every mutation; part of every script cache key.
    generation: u64,
    /// The last successfully built registry. Rebuilt lazily after
    /// [`ThemeService::invalidate`].
    registry: Option<Arc<ThemeRegistry>>,
    scripts: BTreeMap<BootScriptKey, Arc<str>>,
    script_limit: usize,
}

/// DB-backed catalog: built-ins plus uploaded packages and the active
/// selection. The manifest cache and the rendered boot scripts are
/// invalidated by every mutation.
#[derive(Clone)]
pub struct ThemeService {
    pool: SqlitePool,
    write_actor: Option<WriteActorHandle>,
    builtins: Arc<ThemeRegistry>,
    cache: Arc<Mutex<ThemeCache>>,
    /// The embedded default rendered with the engine on; the boot route's
    /// fail-open payload when resolution times out.
    fallback_script: Arc<OnceLock<Arc<str>>>,
    /// Test-only counter: how many times the catalog was rebuilt.
    #[cfg(test)]
    rebuilds: Arc<std::sync::atomic::AtomicUsize>,
}

impl ThemeService {
    /// Build the service around the embedded built-ins. Call
    /// [`Self::with_write_actor`] before any mutation.
    pub fn new(pool: SqlitePool, builtins: ThemeRegistry) -> Self {
        let builtins = Arc::new(builtins);
        let script_limit = script_limit(builtins.list().len());
        Self {
            pool,
            write_actor: None,
            builtins,
            cache: Arc::new(Mutex::new(ThemeCache {
                generation: 0,
                registry: None,
                scripts: BTreeMap::new(),
                script_limit,
            })),
            fallback_script: Arc::new(OnceLock::new()),
            #[cfg(test)]
            rebuilds: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
        }
    }

    /// Attach the write actor — every upload/selection write goes through it.
    pub fn with_write_actor(mut self, handle: WriteActorHandle) -> Self {
        self.write_actor = Some(handle);
        self
    }

    /// The full catalog with source/active flags.
    pub async fn list(&self) -> Result<Vec<ThemeSummary>, ThemeError> {
        let registry = self.registry().await?;
        let active = registry
            .default_theme()
            .map(|theme| theme.id.clone())
            .unwrap_or_else(|| registry.default_id().to_owned());
        let builtin_ids: BTreeSet<&str> = self
            .builtins
            .list()
            .iter()
            .map(|theme| theme.id.as_str())
            .collect();
        Ok(registry
            .list()
            .iter()
            .map(|theme| ThemeSummary {
                id: theme.id.clone(),
                name: theme.name.clone(),
                description: theme.description.clone(),
                source: if builtin_ids.contains(theme.id.as_str()) {
                    ThemeSource::Builtin
                } else {
                    ThemeSource::Upload
                },
                active: theme.id.as_str() == active.as_str(),
            })
            .collect())
    }

    /// The built-in default package, resolved without touching the database.
    /// The boot route uses it as a fail-open-to-static fallback when resolution
    /// times out or the catalog cannot be read.
    pub fn builtin_default(&self) -> Result<Arc<ResolvedTheme>, ThemeError> {
        self.builtins.resolve(None)
    }

    /// The pre-rendered built-in default with the engine treated as enabled.
    /// Cached once, so the timeout fallback allocates nothing per failure.
    pub fn fallback_boot_script(&self) -> Result<Arc<str>, ThemeError> {
        if let Some(script) = self.fallback_script.get() {
            return Ok(Arc::clone(script));
        }
        let theme = self.builtins.resolve(None)?;
        let script: Arc<str> = Arc::from(render_boot_script(&theme, true)?);
        Ok(Arc::clone(self.fallback_script.get_or_init(|| script)))
    }

    /// The resolved active package (the boot payload's source).
    pub async fn active_theme(&self) -> Result<Arc<ResolvedTheme>, ThemeError> {
        self.active_theme_for_profile(None).await
    }

    /// Whether the engine is enabled. Admins use the kill switch to pin every
    /// viewer to the built-in default without redeploying.
    pub async fn engine_enabled(&self) -> Result<bool, ThemeError> {
        Ok(theme_model::engine_enabled(&self.pool).await?)
    }

    /// Toggle the engine kill switch.
    pub async fn set_engine_enabled(&self, enabled: bool) -> Result<(), ThemeError> {
        let actor = self.write_actor.as_ref().ok_or(ThemeError::Unavailable)?;
        let now = crate::util::now_secs()?;
        theme_model::set_engine_enabled(actor, enabled, now).await?;
        self.invalidate().await;
        Ok(())
    }

    /// The package for a viewer. Resolution order: user-selected `theme_id`
    /// → persona preset → server default → any resolvable built-in. A stale
    /// saved theme never fails the boot route. When the engine is disabled the
    /// built-in default wins for everyone.
    pub async fn active_theme_for_profile(
        &self,
        profile: Option<&Profile>,
    ) -> Result<Arc<ResolvedTheme>, ThemeError> {
        let enabled = self.engine_enabled().await?;
        if !enabled {
            return self.builtin_default();
        }
        let registry = self.registry().await?;
        let raw = self.resolve_raw(
            &registry,
            profile.and_then(|p| p.theme_id.as_deref()),
            profile.map(|p| p.kind),
        )?;
        Ok(self.apply_persona_policy(raw, profile.map(|p| p.kind)))
    }

    /// Persona-only resolution (tests and internal callers).
    pub async fn active_theme_for(
        &self,
        kind: Option<ProfileKind>,
    ) -> Result<Arc<ResolvedTheme>, ThemeError> {
        let enabled = self.engine_enabled().await?;
        if !enabled {
            return self.builtin_default();
        }
        let registry = self.registry().await?;
        let raw = self.resolve_raw(&registry, None, kind)?;
        Ok(self.apply_persona_policy(raw, kind))
    }

    /// The render-blocking boot script for a viewer.
    ///
    /// Resolution is a registry map lookup, and the rendered script is cached
    /// per `(resolved theme id, ProfileKind, engine state, generation)`, so a
    /// repeated page load does not re-resolve or re-serialize the package. The
    /// cache is bounded by [`script_limit`] and cleared on every mutation.
    pub async fn boot_script(&self, profile: Option<&Profile>) -> Result<Arc<str>, ThemeError> {
        let enabled = self.engine_enabled().await?;
        let kind = profile.map(|p| p.kind);
        let (theme, generation) = if enabled {
            let (registry, generation) = self.registry_snapshot().await?;
            let theme =
                self.resolve_raw(&registry, profile.and_then(|p| p.theme_id.as_deref()), kind)?;
            (theme, generation)
        } else {
            let generation = self.cache.lock().await.generation;
            (self.builtin_default()?, generation)
        };
        let key = BootScriptKey {
            theme_id: theme.id.clone(),
            kind: kind_key(kind),
            engine_enabled: enabled,
            generation,
        };
        if let Some(script) = self.cache.lock().await.scripts.get(&key) {
            return Ok(Arc::clone(script));
        }

        let script: Arc<str> = Arc::from(render_boot_script(
            &self.apply_persona_policy(theme, kind),
            enabled,
        )?);
        let mut cache = self.cache.lock().await;
        if cache.scripts.len() >= cache.script_limit {
            // Never grow past the documented bound. A clear is cheaper than an
            // eviction policy and this only happens if an external writer
            // mutates the catalog without invalidating this service.
            cache.scripts.clear();
        }
        cache.scripts.insert(key, Arc::clone(&script));
        Ok(script)
    }

    /// Validate a user's selection before persisting it.
    pub async fn validate_selection(&self, id: Option<&str>) -> Result<(), ThemeError> {
        let Some(id) = id else {
            return Ok(());
        };
        let registry = self.registry().await?;
        if registry.get(id).is_none() {
            return Err(ThemeError::Invalid(format!("unknown theme: {id}")));
        }
        registry.resolve(Some(id))?;
        Ok(())
    }

    /// Validate and persist a profile's theme choice in one application-service
    /// call. Ownership is checked against the profile's owner before the write.
    pub async fn select_for_profile(
        &self,
        profile_id: ProfileId,
        user_id: UserId,
        theme_id: Option<&str>,
    ) -> Result<Profile, ThemeError> {
        self.validate_selection(theme_id).await?;
        let actor = self.write_actor.as_ref().ok_or(ThemeError::Unavailable)?;
        // A foreign profile id is not found, not forbidden.
        profile::find_by_id_for_user(&self.pool, profile_id.clone(), user_id).await?;
        Ok(profile::update_theme(&self.pool, actor, profile_id, theme_id).await?)
    }

    /// Resolve a selection without persona policy. Persona policy is applied
    /// only when the payload is built, so the hot script-cache lookup can key
    /// on the raw package id.
    fn resolve_raw(
        &self,
        registry: &ThemeRegistry,
        theme_id: Option<&str>,
        kind: Option<ProfileKind>,
    ) -> Result<Arc<ResolvedTheme>, ThemeError> {
        if let Some(id) = theme_id {
            if registry.get(id).is_some() {
                match registry.resolve(Some(id)) {
                    Ok(theme) => return Ok(theme),
                    Err(err) => {
                        warn!(theme = id, %err, "saved theme is not resolvable; using fallback")
                    }
                }
            } else {
                warn!(
                    theme = id,
                    "saved theme is not in the catalog; using fallback"
                );
            }
        }

        if let Some(id) = persona_preset(kind) {
            if registry.get(id).is_some() {
                if let Ok(theme) = registry.resolve(Some(id)) {
                    return Ok(theme);
                }
            }
        }

        let default = registry.default_id();
        if let Ok(theme) = registry.resolve(Some(default)) {
            return Ok(theme);
        }
        for theme in registry.list() {
            if let Ok(resolved) = registry.resolve(Some(theme.id.as_str())) {
                return Ok(resolved);
            }
        }
        Err(ThemeError::Unknown(default.to_owned()))
    }

    fn apply_persona_policy(
        &self,
        theme: Arc<ResolvedTheme>,
        kind: Option<ProfileKind>,
    ) -> Arc<ResolvedTheme> {
        // Content visibility is policy, not theme choice: a kid profile cannot
        // re-enable rating text by selecting a different package. The clone is
        // deliberate — it builds a policy variant once per cache miss; the
        // shared catalog resolution stays untouched.
        if matches!(kind, Some(ProfileKind::Kid)) && theme.capabilities.show_rating_text {
            let mut adjusted = (*theme).clone();
            adjusted.capabilities.show_rating_text = false;
            return Arc::new(adjusted);
        }
        theme
    }

    /// Validate and store a manifest. Re-importing the same id updates it.
    pub async fn import(&self, manifest_json: &str) -> Result<ThemeSummary, ThemeError> {
        let manifest = parse_manifest(manifest_json)?;
        if self.builtins.get(&manifest.id).is_some() {
            return Err(ThemeError::Builtin(manifest.id));
        }
        let actor = self.write_actor.as_ref().ok_or(ThemeError::Unavailable)?;

        // Validate the complete chain against the current uploads, replacing
        // any previous row with this id so an update resolves the new package.
        let rows = theme_model::find_all(&self.pool).await?;
        let mut themes = self.builtins.list().to_vec();
        for row in &rows {
            if row.id == manifest.id {
                continue;
            }
            match parse_manifest(&row.manifest_json) {
                Ok(existing) => themes.push(Arc::new(existing)),
                Err(err) => warn!(theme = %row.id, %err, "skipping invalid uploaded theme"),
            }
        }
        themes.push(Arc::new(manifest.clone()));
        let active = theme_model::active_id(&self.pool).await?;
        ThemeRegistry::from_manifests(themes, active.clone())
            .resolve(Some(manifest.id.as_str()))?;
        let is_active = active == manifest.id;

        let now = crate::util::now_secs()?;
        let row = theme_model::NewThemeRow {
            id: manifest.id.clone(),
            manifest_json: serde_json::to_string(&manifest)
                .map_err(|err| ThemeError::Invalid(err.to_string()))?,
            created_at: now,
            updated_at: now,
        };
        theme_model::upsert(actor, &row).await?;
        self.invalidate().await;

        Ok(ThemeSummary {
            id: manifest.id,
            name: manifest.name,
            description: manifest.description,
            source: ThemeSource::Upload,
            active: is_active,
        })
    }

    /// Select a package (built-in or uploaded).
    pub async fn activate(&self, id: &str) -> Result<(), ThemeError> {
        let registry = self.registry().await?;
        if registry.get(id).is_none() {
            return Err(ThemeError::Unknown(id.to_owned()));
        }
        // Resolve the full chain before persisting: an orphaned/cyclic package
        // must never become the active theme.
        registry.resolve(Some(id))?;
        let actor = self.write_actor.as_ref().ok_or(ThemeError::Unavailable)?;
        let now = crate::util::now_secs()?;
        theme_model::set_active(actor, id, now).await?;
        self.invalidate().await;
        Ok(())
    }

    /// Delete an uploaded package. Built-ins, the active package, and packages
    /// that another upload extends are immutable.
    pub async fn delete(&self, id: &str) -> Result<(), ThemeError> {
        if self.builtins.get(id).is_some() {
            return Err(ThemeError::Builtin(id.to_owned()));
        }
        // Refuse to orphan a child package; its boot resolution would fail.
        let rows = theme_model::find_all(&self.pool).await?;
        if !rows.iter().any(|row| row.id == id) {
            return Err(ThemeError::Unknown(id.to_owned()));
        }
        for row in &rows {
            if row.id == id {
                continue;
            }
            if let Ok(theme) = parse_manifest(&row.manifest_json) {
                if theme.extends.as_deref() == Some(id) {
                    return Err(ThemeError::InUse(id.to_owned()));
                }
            }
        }
        let active = theme_model::active_id(&self.pool).await?;
        if active == id {
            return Err(ThemeError::Active(id.to_owned()));
        }
        let actor = self.write_actor.as_ref().ok_or(ThemeError::Unavailable)?;
        // A deleted package must not linger in any profile. Clearing the saved
        // selections before removing the row keeps boot on the normal
        // persona/default path instead of the stale-selection fallback + warn.
        profile::clear_theme(actor, id).await?;
        if !theme_model::delete(actor, id).await? {
            return Err(ThemeError::Unknown(id.to_owned()));
        }
        // Repair a concurrent activate/delete race: if the pointer still names
        // the removed row, reset it to the default. Boot also falls back.
        let active_after = theme_model::active_id(&self.pool).await?;
        if active_after == id {
            let now = crate::util::now_secs()?;
            theme_model::set_active(actor, default_theme_id(), now).await?;
        }
        self.invalidate().await;
        Ok(())
    }

    /// Single-flight registry access: concurrent cold readers block on the
    /// same lock, so exactly one rebuild runs and the rest observe its result.
    async fn registry(&self) -> Result<Arc<ThemeRegistry>, ThemeError> {
        self.registry_snapshot()
            .await
            .map(|(registry, _generation)| registry)
    }

    /// Registry plus the cache generation it was built at. The boot path pins
    /// both together so a script is never cached under a newer generation.
    async fn registry_snapshot(&self) -> Result<(Arc<ThemeRegistry>, u64), ThemeError> {
        let mut cache = self.cache.lock().await;
        let generation = cache.generation;
        if let Some(registry) = &cache.registry {
            return Ok((Arc::clone(registry), generation));
        }
        // Hold the lock across the rebuild. `invalidate` takes the same lock,
        // so a concurrent mutation either happens before this rebuild (and is
        // included) or after it (and drops the result again).
        let registry = Arc::new(self.load_registry().await?);
        cache.script_limit = script_limit(registry.list().len());
        cache.registry = Some(Arc::clone(&registry));
        Ok((registry, generation))
    }

    async fn load_registry(&self) -> Result<ThemeRegistry, ThemeError> {
        #[cfg(test)]
        self.rebuilds
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let rows = theme_model::find_all(&self.pool).await?;
        // Built-in manifests are shared, not re-parsed or deep-cloned on every
        // rebuild; only uploads are parsed here, off the read path.
        let mut themes = self.builtins.list().to_vec();
        for row in &rows {
            match parse_manifest(&row.manifest_json) {
                Ok(theme) => themes.push(Arc::new(theme)),
                Err(err) => warn!(theme = %row.id, %err, "skipping invalid uploaded theme"),
            }
        }
        let active = theme_model::active_id(&self.pool).await?;
        Ok(ThemeRegistry::from_manifests(themes, active))
    }

    async fn invalidate(&self) {
        let mut cache = self.cache.lock().await;
        cache.generation = cache.generation.wrapping_add(1);
        cache.registry = None;
        cache.scripts.clear();
    }

    /// Number of catalog rebuilds this service has performed (tests only).
    #[cfg(test)]
    pub(crate) fn rebuild_count(&self) -> usize {
        self.rebuilds.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// `(cached scripts, hard limit)` for the bounded-cache test.
    #[cfg(test)]
    pub(crate) async fn script_cache_usage(&self) -> (usize, usize) {
        let cache = self.cache.lock().await;
        (cache.scripts.len(), cache.script_limit)
    }
}
