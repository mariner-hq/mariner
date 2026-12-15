//! DB-backed catalog and viewer resolution.

use super::{
    ResolvedTheme, ThemeError, ThemeRegistry, ThemeSource, ThemeSummary, boot::render_boot_script,
    default_theme_id, parse_manifest,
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

/// `profile.kind` maps to a built-in package when the viewer has no explicit selection.
fn persona_preset(kind: Option<ProfileKind>) -> Option<&'static str> {
    match kind {
        Some(ProfileKind::Kid) => Some("kid"),
        Some(ProfileKind::Grandparent | ProfileKind::Standard) | None => None,
    }
}

/// Cache key for a persona variant; an anonymous viewer shares the standard slot.
fn kind_key(kind: Option<ProfileKind>) -> &'static str {
    persona_preset(kind).unwrap_or("standard")
}

/// One cached boot script. `generation` keeps a pre-invalidation script from
/// being served after a mutation; the stale entry just becomes unreachable.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct BootScriptKey {
    theme_id: String,
    kind: &'static str,
    engine_enabled: bool,
    generation: u64,
}

/// Two distinct policies: standard (including anonymous and grandparent), kid.
const KIND_SLOTS: usize = 2;

/// Bounded cache: every package x persona variant. The engine flag is in the key
/// defensively; a kill-switch toggle invalidates, so normally one state per generation.
fn script_limit(packages: usize) -> usize {
    packages.max(1) * KIND_SLOTS
}

struct ThemeCache {
    /// Bumped by every mutation; part of every script cache key.
    generation: u64,
    /// Last built registry; rebuilt lazily after [`ThemeService::invalidate`].
    registry: Option<Arc<ThemeRegistry>>,
    scripts: BTreeMap<BootScriptKey, Arc<str>>,
    script_limit: usize,
}

/// DB-backed catalog: built-ins plus uploads and the active selection. Every
/// mutation invalidates the registry cache and the rendered boot scripts.
#[derive(Clone)]
pub struct ThemeService {
    pool: SqlitePool,
    write_actor: Option<WriteActorHandle>,
    builtins: Arc<ThemeRegistry>,
    cache: Arc<Mutex<ThemeCache>>,
    /// The embedded default rendered with the engine on; the boot route's
    /// fail-open payload when resolution times out.
    fallback_script: Arc<OnceLock<Arc<str>>>,
    #[cfg(test)]
    rebuilds: Arc<std::sync::atomic::AtomicUsize>,
}

impl ThemeService {
    /// Build around the embedded built-ins; attach a write actor before mutating.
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

    /// The built-in default, resolved without touching the DB. The boot route's
    /// fail-open fallback when resolution times out or the catalog cannot be read.
    pub fn builtin_default(&self) -> Result<Arc<ResolvedTheme>, ThemeError> {
        self.builtins.resolve(None)
    }

    /// The built-in default pre-rendered with the engine on, cached so the
    /// timeout fallback allocates nothing per failure.
    pub fn fallback_boot_script(&self) -> Result<Arc<str>, ThemeError> {
        if let Some(script) = self.fallback_script.get() {
            return Ok(Arc::clone(script));
        }
        let theme = self.builtins.resolve(None)?;
        let script: Arc<str> = Arc::from(render_boot_script(&theme, true)?);
        Ok(Arc::clone(self.fallback_script.get_or_init(|| script)))
    }

    pub async fn active_theme(&self) -> Result<Arc<ResolvedTheme>, ThemeError> {
        self.active_theme_for_profile(None).await
    }

    /// Whether the engine is on; admins use the kill switch to pin everyone to the built-in default.
    pub async fn engine_enabled(&self) -> Result<bool, ThemeError> {
        Ok(theme_model::engine_enabled(&self.pool).await?)
    }

    pub async fn set_engine_enabled(&self, enabled: bool) -> Result<(), ThemeError> {
        let actor = self.write_actor.as_ref().ok_or(ThemeError::Unavailable)?;
        let now = crate::util::now_secs()?;
        theme_model::set_engine_enabled(actor, enabled, now).await?;
        self.invalidate().await;
        Ok(())
    }

    /// Resolve the package for a viewer: saved `theme_id`, then persona preset,
    /// then server default, then any resolvable built-in. A stale saved theme
    /// never fails boot, and a disabled engine pins everyone to the built-in.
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

    /// The render-blocking boot script for a viewer. Rendered scripts are cached
    /// per (theme id, kind, engine state, generation) so a reload does not
    /// re-resolve or re-serialize; the cache is bounded and cleared on mutation.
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

    /// Validate and persist a profile's theme choice; ownership is checked first.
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

    /// Resolve a selection without persona policy, which is applied only when the
    /// payload is built so the script cache can key on the raw package id.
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

        if let Some(id) = persona_preset(kind)
            && registry.get(id).is_some()
            && let Ok(theme) = registry.resolve(Some(id))
        {
            return Ok(theme);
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
        // re-enable rating text by picking another package. The clone builds a
        // per-cache-miss variant and leaves the shared resolution untouched.
        if matches!(kind, Some(ProfileKind::Kid)) && theme.capabilities.show_rating_text {
            let mut adjusted = (*theme).clone();
            adjusted.layout.nav_set = super::NavSet::Kid;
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

        // Validate the full chain against current uploads, skipping any previous
        // row with this id so an update resolves the new package.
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

    pub async fn activate(&self, id: &str) -> Result<(), ThemeError> {
        let registry = self.registry().await?;
        if registry.get(id).is_none() {
            return Err(ThemeError::Unknown(id.to_owned()));
        }
        // Resolve the full chain first: an orphaned or cyclic package must never go active.
        registry.resolve(Some(id))?;
        let actor = self.write_actor.as_ref().ok_or(ThemeError::Unavailable)?;
        let now = crate::util::now_secs()?;
        theme_model::set_active(actor, id, now).await?;
        self.invalidate().await;
        Ok(())
    }

    /// Delete an upload; built-ins, the active package, and extended packages are immutable.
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
            if let Ok(theme) = parse_manifest(&row.manifest_json)
                && theme.extends.as_deref() == Some(id)
            {
                return Err(ThemeError::InUse(id.to_owned()));
            }
        }
        let active = theme_model::active_id(&self.pool).await?;
        if active == id {
            return Err(ThemeError::Active(id.to_owned()));
        }
        let actor = self.write_actor.as_ref().ok_or(ThemeError::Unavailable)?;
        // Clear saved selections before removing the row, so boot stays on the
        // persona/default path instead of the stale-selection fallback.
        profile::clear_theme(actor, id).await?;
        if !theme_model::delete(actor, id).await? {
            return Err(ThemeError::Unknown(id.to_owned()));
        }
        // Repair an activate/delete race: a pointer still naming the removed row
        // is reset to the default. Boot also falls back.
        let active_after = theme_model::active_id(&self.pool).await?;
        if active_after == id {
            let now = crate::util::now_secs()?;
            theme_model::set_active(actor, default_theme_id(), now).await?;
        }
        self.invalidate().await;
        Ok(())
    }

    /// Single-flight registry access: concurrent cold readers block on one lock,
    /// so exactly one rebuild runs and the rest observe it.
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
        // Hold the lock across the rebuild: `invalidate` needs the same lock, so a
        // mutation either lands before (and is included) or after (and drops this).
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
        // Built-ins are shared, never re-parsed: only uploaded manifests are parsed here.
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
