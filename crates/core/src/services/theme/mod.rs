//! Theme packages: declarative token and layout manifests.
//!
//! A theme is one declarative manifest: CSS token values plus a closed set of
//! layout roles. Built-ins are embedded from `themes/*.json`, so the binary
//! has no runtime file dependency; uploaded packages will use the same
//! registry when persistence lands.

use crate::profile::ProfileKind;
use crate::Profile;
use mariner_db::models::theme as theme_model;
use mariner_db::models::ModelError;
use mariner_db::write_actor::WriteActorHandle;
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use thiserror::Error;
use tokio::sync::RwLock;
use tracing::warn;

/// The manifest schema this binary understands. A package with a newer schema
/// fails loudly instead of half-rendering.
pub const THEME_SCHEMA_VERSION: u32 = 1;

/// The appearance used when no profile/theme has been selected.
pub const DEFAULT_THEME_ID: &str = "mariner-dark";

/// Limits that keep a package from amplifying into the render-blocking boot
/// payload served on every page load.
const MAX_MANIFEST_BYTES: usize = 64 * 1024;
const MAX_ID_LEN: usize = 64;
const MAX_TOKEN_KEY_LEN: usize = 64;
const MAX_TOKEN_COUNT: usize = 512;
const MAX_EXTENDS_DEPTH: usize = 8;

/// Geometry values owned by a layout role, never by a theme token.
const LAYOUT_OWNED_TOKENS: [&str; 5] = [
    "spacing",
    "content-max",
    "focus-width",
    "focus-offset",
    "type-scale-factor",
];

/// The checked-in default theme. `include_str!` keeps `themes/` the single
/// source while still producing a self-contained binary.
const MARINER_DARK: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../themes/mariner-dark.json"
));
const MARINER_LIGHT: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../themes/mariner-light.json"
));
const KID: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../themes/kid.json"
));
const GRANDPARENT: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../themes/grandparent.json"
));
const HIGH_CONTRAST: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../themes/high-contrast.json"
));
const TURTLE: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../themes/turtle.json"
));
const MIDNIGHT_CINEMA: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../themes/midnight-cinema.json"
));
const VAPORWAVE: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../themes/vaporwave.json"
));
const FOREST: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../themes/forest.json"
));
const PAPER: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../themes/paper.json"
));

/// Every built-in package, in catalog order. The first is the default; the
/// persona packs (`kid`, `grandparent`) resolve from `profile.kind`; the
/// accessibility and fun packs are selectable server-wide.
const BUILTIN_MANIFESTS: [&str; 10] = [
    MARINER_DARK,
    MARINER_LIGHT,
    KID,
    GRANDPARENT,
    HIGH_CONTRAST,
    TURTLE,
    MIDNIGHT_CINEMA,
    VAPORWAVE,
    FOREST,
    PAPER,
];

/// A raw theme package as authored on disk. `layout` and `capabilities` are
/// optional so a package can inherit them through `extends`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ThemeManifest {
    pub schema: u32,
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extends: Option<String>,
    #[serde(default)]
    pub tokens: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout: Option<ThemeLayoutPatch>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capabilities: Option<ThemeCapabilitiesPatch>,
}

/// The closed layout vocabulary. The enums make an invalid token a parse
/// error instead of a runtime string check.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum NavRole {
    Rail,
    Top,
    Tiles,
    Bottom,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum NavSet {
    #[default]
    Full,
    Simple,
    Kid,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum TargetSize {
    #[default]
    Standard,
    Large,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Density {
    Compact,
    Comfortable,
    Spacious,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ContentWidth {
    Wide,
    Boxed,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum HeroMode {
    Cinema,
    Simple,
    None,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum CardShape {
    Poster,
    Landscape,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum MotionMode {
    Full,
    Reduced,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ChromeMode {
    Glass,
    Flat,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum FocusMode {
    Subtle,
    Bold,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum TypeScale {
    Standard,
    Large,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ThemeLayout {
    pub nav: NavRole,
    #[serde(default)]
    pub nav_set: NavSet,
    #[serde(default)]
    pub targets: TargetSize,
    pub density: Density,
    pub content: ContentWidth,
    pub hero: HeroMode,
    pub cards: CardShape,
    pub motion: MotionMode,
    pub chrome: ChromeMode,
    pub focus: FocusMode,
    pub type_scale: TypeScale,
}

impl Default for ThemeLayout {
    fn default() -> Self {
        Self {
            nav: NavRole::Rail,
            nav_set: NavSet::Full,
            targets: TargetSize::Standard,
            density: Density::Comfortable,
            content: ContentWidth::Wide,
            hero: HeroMode::Cinema,
            cards: CardShape::Poster,
            motion: MotionMode::Full,
            chrome: ChromeMode::Glass,
            focus: FocusMode::Subtle,
            type_scale: TypeScale::Standard,
        }
    }
}

/// A partial layout, exactly as a package authors it. Missing roles inherit
/// from the parent package (or the defaults), which is what the client
/// resolver previews.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ThemeLayoutPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nav: Option<NavRole>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nav_set: Option<NavSet>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub targets: Option<TargetSize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub density: Option<Density>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<ContentWidth>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hero: Option<HeroMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cards: Option<CardShape>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub motion: Option<MotionMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chrome: Option<ChromeMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focus: Option<FocusMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub type_scale: Option<TypeScale>,
}

impl ThemeLayoutPatch {
    /// Overlay the roles this package declares onto an inherited layout.
    pub fn apply(&self, layout: &mut ThemeLayout) {
        macro_rules! apply {
            ($field:ident) => {
                if let Some(value) = self.$field {
                    layout.$field = value;
                }
            };
        }
        apply!(nav);
        apply!(nav_set);
        apply!(targets);
        apply!(density);
        apply!(content);
        apply!(hero);
        apply!(cards);
        apply!(motion);
        apply!(chrome);
        apply!(focus);
        apply!(type_scale);
    }
}

/// Presentation policy that travels with a persona package. Access control
/// never depends on this (it is appearance, not authorization).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ThemeCapabilities {
    pub show_rating_text: bool,
}

/// A partial capability set; missing values inherit from the parent package.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ThemeCapabilitiesPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub show_rating_text: Option<bool>,
}

impl ThemeCapabilitiesPatch {
    /// Overlay the capabilities this package declares onto inherited values.
    pub fn apply(&self, capabilities: &mut ThemeCapabilities) {
        if let Some(value) = self.show_rating_text {
            capabilities.show_rating_text = value;
        }
    }
}

impl Default for ThemeCapabilities {
    fn default() -> Self {
        Self {
            show_rating_text: true,
        }
    }
}

/// A package after `extends` has been resolved: concrete tokens, layout, and
/// capabilities. This is what the boot payload and the client consume.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedTheme {
    pub schema: u32,
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub tokens: BTreeMap<String, String>,
    pub layout: ThemeLayout,
    pub capabilities: ThemeCapabilities,
}

/// Where a package came from.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ThemeSource {
    Builtin,
    Upload,
}

/// List-page projection for the theme catalog.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ThemeSummary {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub source: ThemeSource,
    pub active: bool,
}

/// Theme loading/resolution failures.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ThemeError {
    #[error("unsupported theme schema {found} (expected {expected})")]
    UnsupportedSchema { found: u32, expected: u32 },
    #[error("invalid theme manifest: {0}")]
    Invalid(String),
    #[error("unknown theme: {0}")]
    Unknown(String),
    #[error("theme `{0}` is part of an `extends` cycle")]
    Cycle(String),
    #[error("theme `{child}` extends unknown theme `{parent}`")]
    UnknownParent { child: String, parent: String },
    #[error("theme writes are unavailable")]
    Unavailable,
    #[error(transparent)]
    Repository(#[from] ModelError),
    #[error("built-in theme `{0}` cannot be modified")]
    Builtin(String),
    #[error("active theme `{0}` cannot be deleted")]
    Active(String),
    #[error("theme `{0}` is extended by another uploaded package")]
    InUse(String),
}

/// In-process registry of theme packages. Phase 1 holds built-ins only; the
/// upload path will register custom packages here.
#[derive(Debug, Clone)]
pub struct ThemeRegistry {
    themes: Vec<ThemeManifest>,
    default_id: String,
}

impl ThemeRegistry {
    /// Parse and validate every embedded package, then verify each `extends`
    /// chain. Used by tests and by [`Self::builtin`].
    pub fn try_builtin() -> Result<Self, ThemeError> {
        let themes = BUILTIN_MANIFESTS
            .iter()
            .map(|raw| parse_manifest(raw))
            .collect::<Result<Vec<_>, _>>()?;
        if !themes.iter().any(|theme| theme.id == DEFAULT_THEME_ID) {
            return Err(ThemeError::Invalid(format!(
                "default theme id `{DEFAULT_THEME_ID}` missing"
            )));
        }
        let registry = Self::from_manifests(themes, DEFAULT_THEME_ID);
        for theme in registry.list() {
            registry.resolve(Some(theme.id.as_str()))?;
        }
        Ok(registry)
    }

    /// Startup constructor: a checked-in manifest that fails to parse is a
    /// build invariant violation, so fail fast rather than serve a broken UI.
    pub fn builtin() -> Self {
        Self::try_builtin().unwrap_or_else(|err| panic!("invalid built-in theme manifest: {err}"))
    }

    /// Build a registry from already-parsed packages. `default_id` may name a
    /// missing package; resolution falls back to the first entry.
    pub fn from_manifests(themes: Vec<ThemeManifest>, default_id: impl Into<String>) -> Self {
        // First declaration wins; a duplicate id (built-in/upload collision or
        // a hand-edited table) must never silently shadow or double-list.
        let mut seen = BTreeSet::new();
        let themes = themes
            .into_iter()
            .filter(|theme| seen.insert(theme.id.clone()))
            .collect();
        Self {
            themes,
            default_id: default_id.into(),
        }
    }

    /// The selected package id.
    pub fn default_id(&self) -> &str {
        &self.default_id
    }

    /// Every registered package, in declaration order.
    pub fn list(&self) -> &[ThemeManifest] {
        &self.themes
    }

    /// One package by id.
    pub fn get(&self, id: &str) -> Option<&ThemeManifest> {
        self.themes.iter().find(|theme| theme.id == id)
    }

    /// The default package, if the registry has one.
    pub fn default_theme(&self) -> Option<&ThemeManifest> {
        self.get(&self.default_id).or_else(|| self.themes.first())
    }

    /// Resolve `id` (or the default) through its `extends` chain.
    pub fn resolve(&self, id: Option<&str>) -> Result<ResolvedTheme, ThemeError> {
        let start = match id {
            Some(id) => self
                .get(id)
                .ok_or_else(|| ThemeError::Unknown(id.to_owned()))?,
            None => self.default_theme().ok_or_else(|| {
                ThemeError::Unknown(format!("default theme `{}`", self.default_id))
            })?,
        };
        self.resolve_chain(start, &mut BTreeSet::new())
    }

    fn resolve_chain(
        &self,
        theme: &ThemeManifest,
        seen: &mut BTreeSet<String>,
    ) -> Result<ResolvedTheme, ThemeError> {
        if !seen.insert(theme.id.clone()) {
            return Err(ThemeError::Cycle(theme.id.clone()));
        }
        if seen.len() > MAX_EXTENDS_DEPTH {
            return Err(ThemeError::Invalid(format!(
                "`extends` chain is deeper than {MAX_EXTENDS_DEPTH}"
            )));
        }

        let (mut tokens, mut layout, mut capabilities, parent_description) =
            match theme.extends.as_deref() {
                Some(parent_id) => {
                    let parent = self
                        .get(parent_id)
                        .ok_or_else(|| ThemeError::UnknownParent {
                            child: theme.id.clone(),
                            parent: parent_id.to_owned(),
                        })?;
                    let resolved = self.resolve_chain(parent, seen)?;
                    (
                        resolved.tokens,
                        resolved.layout,
                        resolved.capabilities,
                        resolved.description,
                    )
                }
                None => (
                    BTreeMap::new(),
                    ThemeLayout::default(),
                    ThemeCapabilities::default(),
                    None,
                ),
            };

        tokens.extend(theme.tokens.clone());
        if tokens.len() > MAX_TOKEN_COUNT {
            // A chain of legal packages must not resolve past the ceiling the
            // client guard enforces, or the boot payload would be rejected and
            // every consumer would render without a theme.
            return Err(ThemeError::Invalid(format!(
                "resolved theme declares more than {MAX_TOKEN_COUNT} tokens"
            )));
        }
        if let Some(child_layout) = &theme.layout {
            child_layout.apply(&mut layout);
        }
        if let Some(child_capabilities) = &theme.capabilities {
            child_capabilities.apply(&mut capabilities);
        }

        Ok(ResolvedTheme {
            schema: theme.schema,
            id: theme.id.clone(),
            name: theme.name.clone(),
            description: theme.description.clone().or(parent_description),
            tokens,
            layout,
            capabilities,
        })
    }
}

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

    /// The resolved active package (the boot payload's source).
    pub async fn active_theme(&self) -> Result<ResolvedTheme, ThemeError> {
        self.active_theme_for_profile(None).await
    }

    /// The package for a viewer. Resolution order: user-selected `theme_id`
    /// → persona preset → server default → any resolvable built-in. A stale
    /// saved theme never fails the boot route.
    pub async fn active_theme_for_profile(
        &self,
        profile: Option<&Profile>,
    ) -> Result<ResolvedTheme, ThemeError> {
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
            name: manifest.name.clone(),
            description: manifest.description.clone(),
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
            theme_model::set_active(actor, DEFAULT_THEME_ID, now).await?;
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

/// Parse and validate a theme package. Public because uploaded manifests and
/// embedded built-ins go through the same gate.
pub fn parse_manifest(raw: &str) -> Result<ThemeManifest, ThemeError> {
    if raw.len() > MAX_MANIFEST_BYTES {
        return Err(ThemeError::Invalid(format!(
            "manifest must be at most {MAX_MANIFEST_BYTES} bytes"
        )));
    }
    let manifest: ThemeManifest =
        serde_json::from_str(raw).map_err(|err| ThemeError::Invalid(err.to_string()))?;
    if manifest.schema != THEME_SCHEMA_VERSION {
        return Err(ThemeError::UnsupportedSchema {
            found: manifest.schema,
            expected: THEME_SCHEMA_VERSION,
        });
    }
    if !is_valid_id(&manifest.id) || manifest.id.len() > MAX_ID_LEN {
        return Err(ThemeError::Invalid(format!(
            "id must match ^[a-z0-9][a-z0-9-]*$ and be at most {MAX_ID_LEN} bytes"
        )));
    }
    if manifest.name.trim().is_empty() || manifest.name.chars().count() > 120 {
        return Err(ThemeError::Invalid(
            "name must be 1–120 characters".to_owned(),
        ));
    }
    if let Some(description) = &manifest.description {
        if description.chars().count() > 280 {
            return Err(ThemeError::Invalid(
                "description must be at most 280 characters".to_owned(),
            ));
        }
    }
    if let Some(parent) = manifest.extends.as_deref() {
        if !is_valid_id(parent) || parent.len() > MAX_ID_LEN {
            return Err(ThemeError::Invalid(format!(
                "extends `{parent}` is not a valid theme id"
            )));
        }
        if parent == manifest.id {
            return Err(ThemeError::Cycle(manifest.id));
        }
    }
    if manifest.tokens.len() > MAX_TOKEN_COUNT {
        return Err(ThemeError::Invalid(format!(
            "a theme may declare at most {MAX_TOKEN_COUNT} tokens"
        )));
    }
    for (key, value) in &manifest.tokens {
        if !is_valid_token_key(key) || key.len() > MAX_TOKEN_KEY_LEN {
            return Err(ThemeError::Invalid(format!(
                "invalid token name: {key} (max {MAX_TOKEN_KEY_LEN} bytes)"
            )));
        }
        if LAYOUT_OWNED_TOKENS.contains(&key.as_str()) || key.starts_with("shell-") {
            return Err(ThemeError::Invalid(format!(
                "token `{key}` is layout-owned; use the layout role"
            )));
        }
        if !is_safe_token_value(value) {
            return Err(ThemeError::Invalid(format!(
                "token `{key}` contains an unsupported value"
            )));
        }
    }
    Ok(manifest)
}

fn is_valid_id(value: &str) -> bool {
    let mut chars = value.chars();
    match chars.next() {
        Some(first) if first.is_ascii_lowercase() || first.is_ascii_digit() => {
            chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        }
        _ => false,
    }
}

fn is_valid_token_key(value: &str) -> bool {
    let mut chars = value.chars();
    match chars.next() {
        Some(first) if first.is_ascii_lowercase() => {
            chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        }
        _ => false,
    }
}

fn is_safe_token_value(value: &str) -> bool {
    if value.is_empty() || value.len() > 512 {
        return false;
    }
    let safe = value.chars().all(|c| {
        c.is_ascii_alphanumeric()
            || matches!(
                c,
                '#' | '%' | '.' | ',' | '(' | ')' | '*' | '+' | '/' | '\'' | '"' | '-' | ' '
            )
    });
    if !safe {
        return false;
    }
    let lower = value.to_ascii_lowercase();
    ![
        "url(",
        "expression(",
        "@import",
        "javascript:",
        "/*",
        "*/",
        "image-set(",
        "//",
    ]
    .iter()
    .any(|part| lower.contains(part))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn registry_with(themes: Vec<ThemeManifest>) -> ThemeRegistry {
        ThemeRegistry {
            themes,
            default_id: DEFAULT_THEME_ID.to_owned(),
        }
    }

    fn manifest(id: &str, extends: Option<&str>, tokens: &[(&str, &str)]) -> ThemeManifest {
        ThemeManifest {
            schema: THEME_SCHEMA_VERSION,
            id: id.to_owned(),
            name: id.to_owned(),
            description: None,
            extends: extends.map(str::to_owned),
            tokens: tokens
                .iter()
                .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
                .collect(),
            layout: None,
            capabilities: None,
        }
    }

    #[test]
    fn builtin_manifest_parses_and_is_complete() {
        let registry = ThemeRegistry::try_builtin().expect("built-in themes must parse");
        assert!(registry.list().len() >= 10);
        let theme = registry.default_theme().expect("default theme exists");
        assert_eq!(theme.id, DEFAULT_THEME_ID);
        assert_eq!(theme.schema, THEME_SCHEMA_VERSION);
        assert!(theme.tokens.len() > 100, "every token must be declared");
        assert!(theme.layout.is_some());
    }

    #[test]
    fn persona_packs_override_layout_and_capabilities() {
        let registry = ThemeRegistry::try_builtin().expect("built-in themes must parse");

        let kid = registry.resolve(Some("kid")).expect("kid resolves");
        assert_eq!(kid.layout.nav, NavRole::Bottom);
        assert_eq!(kid.layout.nav_set, NavSet::Kid);
        assert_eq!(kid.layout.targets, TargetSize::Large);
        assert_eq!(kid.layout.focus, FocusMode::Bold);
        assert!(!kid.capabilities.show_rating_text);

        let grandparent = registry
            .resolve(Some("grandparent"))
            .expect("grandparent resolves");
        assert_eq!(grandparent.layout.nav, NavRole::Rail);
        assert_eq!(grandparent.layout.nav_set, NavSet::Simple);
        assert_eq!(grandparent.layout.targets, TargetSize::Large);
        assert_eq!(grandparent.layout.hero, HeroMode::None);
        assert_eq!(grandparent.layout.type_scale, TypeScale::Large);
        assert_eq!(grandparent.layout.motion, MotionMode::Reduced);
        assert!(grandparent.capabilities.show_rating_text);

        let light = registry
            .resolve(Some("mariner-light"))
            .expect("mariner-light resolves");
        assert_eq!(
            light.tokens.get("color-scheme").map(String::as_str),
            Some("light")
        );
    }

    #[test]
    fn resolve_defaults_to_the_default_package() {
        let registry = ThemeRegistry::try_builtin().expect("built-in theme must parse");
        let resolved = registry.resolve(None).expect("default resolves");
        assert_eq!(resolved.id, DEFAULT_THEME_ID);
        assert_eq!(resolved.layout.nav, NavRole::Rail);
        assert!(resolved.capabilities.show_rating_text);
        assert_eq!(
            resolved
                .tokens
                .get("surface-container-high")
                .map(String::as_str),
            Some("#2a2a2b")
        );
    }

    #[test]
    fn resolve_merges_parent_tokens_and_child_layout() {
        let mut parent = manifest("parent", None, &[("accent", "#000"), ("bg", "#111")]);
        parent.layout = Some(ThemeLayoutPatch {
            density: Some(Density::Compact),
            type_scale: Some(TypeScale::Large),
            ..ThemeLayoutPatch::default()
        });
        let mut child = manifest("child", Some("parent"), &[("accent", "#fff")]);
        child.layout = Some(ThemeLayoutPatch {
            nav: Some(NavRole::Tiles),
            ..ThemeLayoutPatch::default()
        });
        let registry = registry_with(vec![parent, child]);

        let resolved = registry.resolve(Some("child")).expect("resolves");
        assert_eq!(
            resolved.tokens.get("accent").map(String::as_str),
            Some("#fff")
        );
        assert_eq!(resolved.tokens.get("bg").map(String::as_str), Some("#111"));
        assert_eq!(resolved.layout.nav, NavRole::Tiles);
        // Omitted roles inherit the parent's non-default values.
        assert_eq!(resolved.layout.density, Density::Compact);
        assert_eq!(resolved.layout.type_scale, TypeScale::Large);
    }

    #[test]
    fn resolve_rejects_a_cycle() {
        let registry = registry_with(vec![
            manifest("a", Some("b"), &[]),
            manifest("b", Some("a"), &[]),
        ]);
        assert_eq!(
            registry.resolve(Some("a")),
            Err(ThemeError::Cycle("a".to_owned()))
        );
    }

    #[test]
    fn resolve_rejects_unknown_parent() {
        let registry = registry_with(vec![manifest("a", Some("missing"), &[])]);
        assert_eq!(
            registry.resolve(Some("a")),
            Err(ThemeError::UnknownParent {
                child: "a".to_owned(),
                parent: "missing".to_owned(),
            })
        );
    }

    #[test]
    fn catalog_lists_the_builtins() {
        let registry = ThemeRegistry::try_builtin().expect("built-in themes must parse");
        let themes = registry.list();
        assert!(themes.len() >= 10);
        assert_eq!(themes[0].id, DEFAULT_THEME_ID);
        assert!(themes.iter().any(|theme| theme.id == "kid"));
        assert!(themes.iter().any(|theme| theme.id == "grandparent"));
        assert!(themes.iter().any(|theme| theme.id == "mariner-light"));
        assert!(themes.iter().any(|theme| theme.id == "vaporwave"));
    }

    #[test]
    fn rejects_layout_owned_tokens() {
        let raw = r#"{"schema":1,"id":"x","name":"X","tokens":{"spacing":"0.3rem"}}"#;
        assert!(matches!(parse_manifest(raw), Err(ThemeError::Invalid(_))));

        let raw = r#"{"schema":1,"id":"x","name":"X","tokens":{"shell-main-top":"9rem"}}"#;
        assert!(matches!(parse_manifest(raw), Err(ThemeError::Invalid(_))));
    }

    #[test]
    fn rejects_oversized_manifests_ids_and_token_keys() {
        let huge = format!(
            r#"{{"schema":1,"id":"x","name":"X","description":"{}"}}"#,
            "a".repeat(MAX_MANIFEST_BYTES)
        );
        assert!(matches!(parse_manifest(&huge), Err(ThemeError::Invalid(_))));

        let long_id = format!(
            r#"{{"schema":1,"id":"{}","name":"X"}}"#,
            "a".repeat(MAX_ID_LEN + 1)
        );
        assert!(matches!(
            parse_manifest(&long_id),
            Err(ThemeError::Invalid(_))
        ));

        let long_key = format!(
            r##"{{"schema":1,"id":"x","name":"X","tokens":{{"{}":"#000"}}}}"##,
            "a".repeat(MAX_TOKEN_KEY_LEN + 1)
        );
        assert!(matches!(
            parse_manifest(&long_key),
            Err(ThemeError::Invalid(_))
        ));
    }

    #[test]
    fn rejects_external_image_references() {
        for value in [
            "image-set(\"//host/x.png\" 1x)",
            "-webkit-image-set(\"https://x\" 1x)",
        ] {
            let raw =
                format!(r#"{{"schema":1,"id":"x","name":"X","tokens":{{"logo":"{value}"}}}}"#);
            assert!(
                matches!(parse_manifest(&raw), Err(ThemeError::Invalid(_))),
                "expected {value} to be rejected"
            );
        }
    }

    #[test]
    fn rejects_a_resolved_theme_past_the_token_ceiling() {
        let mut parent = manifest("parent", None, &[]);
        parent.tokens = (0..MAX_TOKEN_COUNT)
            .map(|index| (format!("p{index}"), "#000".to_owned()))
            .collect();
        let mut child = manifest("child", Some("parent"), &[]);
        child.tokens = (0..MAX_TOKEN_COUNT)
            .map(|index| (format!("c{index}"), "#fff".to_owned()))
            .collect();
        let registry = registry_with(vec![parent, child]);
        assert!(matches!(
            registry.resolve(Some("child")),
            Err(ThemeError::Invalid(_))
        ));
    }

    #[test]
    fn rejects_an_extends_chain_past_the_depth_ceiling() {
        let mut themes = Vec::new();
        for index in 0..=MAX_EXTENDS_DEPTH {
            let parent = if index == 0 {
                None
            } else {
                Some(format!("t{}", index - 1))
            };
            themes.push(manifest(&format!("t{index}"), parent.as_deref(), &[]));
        }
        let registry = registry_with(themes);
        assert!(matches!(
            registry.resolve(Some(&format!("t{MAX_EXTENDS_DEPTH}"))),
            Err(ThemeError::Invalid(_))
        ));
    }

    #[test]
    fn duplicate_ids_keep_the_first_declaration() {
        let registry = ThemeRegistry::from_manifests(
            vec![
                manifest("dup", None, &[("accent", "#000")]),
                manifest("dup", None, &[("accent", "#fff")]),
            ],
            DEFAULT_THEME_ID,
        );
        assert_eq!(registry.list().len(), 1);
        assert_eq!(
            registry
                .resolve(Some("dup"))
                .expect("resolves")
                .tokens
                .get("accent")
                .map(String::as_str),
            Some("#000")
        );
    }

    #[tokio::test]
    async fn user_theme_wins_then_persona_then_default() {
        let db = crate::test_support::test_db().await;
        let service = ThemeService::new(db.pool.clone(), ThemeRegistry::builtin());

        let user = profile_with(Some("mariner-light"), ProfileKind::Standard);
        let resolved = service
            .active_theme_for_profile(Some(&user))
            .await
            .expect("user theme resolves");
        assert_eq!(resolved.id, "mariner-light");

        let missing = profile_with(Some("deleted-theme"), ProfileKind::Standard);
        let resolved = service
            .active_theme_for_profile(Some(&missing))
            .await
            .expect("stale user theme falls back");
        assert_eq!(resolved.id, DEFAULT_THEME_ID);

        let kid = profile_with(Some("mariner-light"), ProfileKind::Kid);
        let resolved = service
            .active_theme_for_profile(Some(&kid))
            .await
            .expect("kid user theme resolves");
        assert_eq!(resolved.id, "mariner-light");
        assert!(
            !resolved.capabilities.show_rating_text,
            "kid policy must survive a theme override"
        );

        let kid_default = profile_with(None, ProfileKind::Kid);
        let resolved = service
            .active_theme_for_profile(Some(&kid_default))
            .await
            .expect("kid default resolves");
        assert_eq!(resolved.id, "kid");
    }

    fn profile_with(theme_id: Option<&str>, kind: ProfileKind) -> Profile {
        Profile {
            id: crate::ProfileId::new(),
            user_id: crate::UserId::new(),
            display_name: "Test".to_owned(),
            kind,
            avatar_key: None,
            theme_id: theme_id.map(str::to_owned),
            max_content_rating: None,
            created_at: 0,
            updated_at: 0,
        }
    }

    #[tokio::test]
    async fn imports_activates_and_deletes_an_uploaded_theme() {
        let db = crate::test_support::test_db().await;
        let service = ThemeService::new(db.pool.clone(), ThemeRegistry::builtin())
            .with_write_actor(db.handle.clone());

        let manifest = r##"{
            "schema": 1,
            "id": "custom",
            "name": "Custom",
            "tokens": {"surface": "#000"},
            "layout": {
                "nav": "top",
                "density": "compact",
                "content": "boxed",
                "hero": "none",
                "cards": "landscape",
                "motion": "reduced",
                "chrome": "flat",
                "focus": "bold",
                "typeScale": "large"
            }
        }"##;
        let imported = service.import(manifest).await.expect("import");
        assert_eq!(imported.source, ThemeSource::Upload);
        assert!(!imported.active);

        let list = service.list().await.expect("list");
        assert!(list
            .iter()
            .any(|theme| theme.id == "custom" && theme.source == ThemeSource::Upload));

        service.activate("custom").await.expect("activate");
        let active = service.active_theme().await.expect("active");
        assert_eq!(active.id, "custom");
        assert_eq!(active.layout.nav, NavRole::Top);

        assert_eq!(
            service.delete("custom").await,
            Err(ThemeError::Active("custom".to_owned()))
        );
        service
            .activate(DEFAULT_THEME_ID)
            .await
            .expect("re-activate default");
        service.delete("custom").await.expect("delete");
        assert!(service
            .list()
            .await
            .expect("list")
            .iter()
            .all(|theme| theme.id != "custom"));
    }

    #[tokio::test]
    async fn delete_refuses_a_parent_that_is_extended() {
        let db = crate::test_support::test_db().await;
        let service = ThemeService::new(db.pool.clone(), ThemeRegistry::builtin())
            .with_write_actor(db.handle.clone());

        let base = r##"{"schema":1,"id":"base","name":"Base","tokens":{"surface":"#111"}}"##;
        let child = r##"{"schema":1,"id":"child","name":"Child","extends":"base","tokens":{"accent":"#222"}}"##;
        service.import(base).await.expect("import base");
        service.import(child).await.expect("import child");

        assert_eq!(
            service.delete("base").await,
            Err(ThemeError::InUse("base".to_owned()))
        );
        service.delete("child").await.expect("delete child");
        service.delete("base").await.expect("delete base");
    }

    #[tokio::test]
    async fn rejects_builtin_ids_and_invalid_manifests() {
        let db = crate::test_support::test_db().await;
        let service = ThemeService::new(db.pool.clone(), ThemeRegistry::builtin())
            .with_write_actor(db.handle.clone());

        let builtin = r#"{"schema":1,"id":"mariner-dark","name":"Nope"}"#;
        assert!(matches!(
            service.import(builtin).await,
            Err(ThemeError::Builtin(_))
        ));

        let invalid = r#"{"schema":1,"id":"bad","name":"Bad","tokens":{"background":"url(evil)"}}"#;
        assert!(matches!(
            service.import(invalid).await,
            Err(ThemeError::Invalid(_))
        ));
    }
}
