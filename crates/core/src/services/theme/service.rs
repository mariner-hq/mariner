//! DB-backed catalog and viewer resolution.

use super::{
    default_theme_id, parse_manifest, ResolvedTheme, ThemeError, ThemeRegistry, ThemeSource,
    ThemeSummary,
};
use crate::profile::ProfileKind;
use crate::{Profile, ProfileId, UserId};
use mariner_db::models::profile;
use mariner_db::models::theme as theme_model;
use mariner_db::write_actor::WriteActorHandle;
use sqlx::SqlitePool;
use std::collections::BTreeSet;
use std::sync::Arc;
use tokio::sync::RwLock;
use tracing::warn;

/// DB-backed catalog: built-ins plus uploaded packages and the active
/// selection. The manifest cache is invalidated by every mutation.
#[derive(Clone)]
pub struct ThemeService {
    pool: SqlitePool,
    write_actor: Option<WriteActorHandle>,
    builtins: Arc<ThemeRegistry>,
    cache: Arc<RwLock<Option<Arc<ThemeRegistry>>>>,
}

impl ThemeService {
    /// Build the service around the embedded built-ins. Call
    /// [`Self::with_write_actor`] before any mutation.
    pub fn new(pool: SqlitePool, builtins: ThemeRegistry) -> Self {
        Self {
            pool,
            write_actor: None,
            builtins: Arc::new(builtins),
            cache: Arc::new(RwLock::new(None)),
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
    pub fn builtin_default(&self) -> Result<ResolvedTheme, ThemeError> {
        self.builtins.resolve(None)
    }

    /// The resolved active package (the boot payload's source).
    pub async fn active_theme(&self) -> Result<ResolvedTheme, ThemeError> {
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
    ) -> Result<ResolvedTheme, ThemeError> {
        if !self.engine_enabled().await? {
            return self.builtin_default();
        }
        let registry = self.registry().await?;
        self.resolve_for(
            &registry,
            profile.and_then(|p| p.theme_id.as_deref()),
            profile.map(|p| p.kind),
        )
    }

    /// Persona-only resolution (tests and internal callers).
    pub async fn active_theme_for(
        &self,
        kind: Option<ProfileKind>,
    ) -> Result<ResolvedTheme, ThemeError> {
        if !self.engine_enabled().await? {
            return self.builtin_default();
        }
        let registry = self.registry().await?;
        self.resolve_for(&registry, None, kind)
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

    fn resolve_for(
        &self,
        registry: &ThemeRegistry,
        theme_id: Option<&str>,
        kind: Option<ProfileKind>,
    ) -> Result<ResolvedTheme, ThemeError> {
        if let Some(id) = theme_id {
            if registry.get(id).is_some() {
                match registry.resolve(Some(id)) {
                    Ok(theme) => return Ok(self.apply_persona_policy(theme, kind)),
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

        if let Some(id) = match kind {
            Some(ProfileKind::Kid) => Some("kid"),
            Some(ProfileKind::Grandparent) => Some("grandparent"),
            _ => None,
        } {
            if registry.get(id).is_some() {
                if let Ok(theme) = registry.resolve(Some(id)) {
                    return Ok(self.apply_persona_policy(theme, kind));
                }
            }
        }

        let default = registry.default_id();
        if let Ok(theme) = registry.resolve(Some(default)) {
            return Ok(self.apply_persona_policy(theme, kind));
        }
        for theme in registry.list() {
            if let Ok(resolved) = registry.resolve(Some(theme.id.as_str())) {
                return Ok(self.apply_persona_policy(resolved, kind));
            }
        }
        Err(ThemeError::Unknown(default.to_owned()))
    }

    fn apply_persona_policy(
        &self,
        mut theme: ResolvedTheme,
        kind: Option<ProfileKind>,
    ) -> ResolvedTheme {
        // Content visibility is policy, not theme choice: a kid profile cannot
        // re-enable rating text by selecting a different package.
        if matches!(kind, Some(ProfileKind::Kid)) {
            theme.capabilities.show_rating_text = false;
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
                Ok(existing) => themes.push(existing),
                Err(err) => warn!(theme = %row.id, %err, "skipping invalid uploaded theme"),
            }
        }
        themes.push(manifest.clone());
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

    async fn registry(&self) -> Result<Arc<ThemeRegistry>, ThemeError> {
        if let Some(cached) = self.cache.read().await.clone() {
            return Ok(cached);
        }
        // Single-flight: hold the write lock across the rebuild so concurrent
        // cold reads (every hard page load fetches the boot payload) cannot
        // stampede the DB/parser. `invalidate` also takes the write lock, so
        // a mutation can never be overwritten by a stale in-flight rebuild.
        let mut cache = self.cache.write().await;
        if let Some(cached) = cache.clone() {
            return Ok(cached);
        }
        let rows = theme_model::find_all(&self.pool).await?;
        let mut themes = self.builtins.list().to_vec();
        for row in &rows {
            match parse_manifest(&row.manifest_json) {
                Ok(theme) => themes.push(theme),
                Err(err) => warn!(theme = %row.id, %err, "skipping invalid uploaded theme"),
            }
        }
        let active = theme_model::active_id(&self.pool).await?;
        let registry = Arc::new(ThemeRegistry::from_manifests(themes, active));
        *cache = Some(registry.clone());
        Ok(registry)
    }

    async fn invalidate(&self) {
        *self.cache.write().await = None;
    }
}
