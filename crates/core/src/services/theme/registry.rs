//! Built-in package embedding and the in-memory registry.
//!
//! Resolution is a pure function of the manifest graph, so every `extends`
//! chain is resolved once when the registry is built. The read path is then a
//! map lookup plus an `Arc::clone` — it never re-merges token maps or
//! re-parses a manifest.

use super::{
    contract, default_theme_id, parse_manifest, ResolvedTheme, ThemeCapabilities, ThemeError,
    ThemeLayout, ThemeManifest,
};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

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

/// In-process registry of theme packages. Built-ins and uploads are held as
/// shared manifests; each package's resolved form is precomputed at build
/// time, so [`Self::resolve`] never touches the token maps.
#[derive(Debug, Clone)]
pub struct ThemeRegistry {
    /// Packages in catalog order. An `Arc` keeps a rebuild from deep-cloning
    /// the embedded built-ins.
    themes: Vec<Arc<ThemeManifest>>,
    /// `id -> index into themes`, so lookups never scan the catalog.
    index: BTreeMap<String, usize>,
    /// One resolution per package id. `Err` preserves the exact failure the
    /// old recursive resolver produced for that package, so a single broken
    /// upload cannot poison the rest of the catalog.
    resolved: BTreeMap<String, Result<Arc<ResolvedTheme>, ThemeError>>,
    default_id: String,
}

impl ThemeRegistry {
    /// Parse and validate every embedded package, then verify each `extends`
    /// chain. Used by tests and by [`Self::builtin`].
    pub fn try_builtin() -> Result<Self, ThemeError> {
        let themes = BUILTIN_MANIFESTS
            .iter()
            .map(|raw| parse_manifest(raw).map(Arc::new))
            .collect::<Result<Vec<_>, _>>()?;
        if !themes.iter().any(|theme| theme.id == default_theme_id()) {
            return Err(ThemeError::Invalid(format!(
                "default theme id `{}` missing",
                default_theme_id()
            )));
        }
        let registry = Self::from_manifests(themes, default_theme_id());
        for theme in registry.list() {
            registry.resolve(Some(theme.id.as_str()))?;
        }
        Ok(registry)
    }

    /// Startup constructor: a checked-in manifest that fails to parse is a
    /// build invariant violation, so fail fast rather than serve a broken UI.
    #[allow(clippy::panic)] // checked-in manifests; a parse failure is a build defect
    pub fn builtin() -> Self {
        Self::try_builtin().unwrap_or_else(|err| panic!("invalid built-in theme manifest: {err}"))
    }

    /// Build a registry from already-parsed packages. `default_id` may name a
    /// missing package; resolution falls back to the first entry.
    ///
    /// Every package is resolved here, once. Packages that cannot resolve are
    /// kept in the catalog with their error; [`Self::resolve`] replays it.
    pub fn from_manifests(themes: Vec<Arc<ThemeManifest>>, default_id: impl Into<String>) -> Self {
        // First declaration wins; a duplicate id (built-in/upload collision or
        // a hand-edited table) must never silently shadow or double-list.
        let mut seen = BTreeSet::new();
        let themes: Vec<Arc<ThemeManifest>> = themes
            .into_iter()
            .filter(|theme| seen.insert(theme.id.clone()))
            .collect();
        let index = themes
            .iter()
            .enumerate()
            .map(|(position, theme)| (theme.id.clone(), position))
            .collect();
        let mut registry = Self {
            themes,
            index,
            resolved: BTreeMap::new(),
            default_id: default_id.into(),
        };
        registry.resolved = registry
            .themes
            .iter()
            .map(|theme| {
                (
                    theme.id.clone(),
                    registry
                        .resolve_chain(theme, &mut BTreeSet::new())
                        .map(Arc::new),
                )
            })
            .collect();
        registry
    }

    /// The selected package id.
    pub fn default_id(&self) -> &str {
        &self.default_id
    }

    /// Every registered package, in declaration order.
    pub fn list(&self) -> &[Arc<ThemeManifest>] {
        &self.themes
    }

    /// One package by id.
    pub fn get(&self, id: &str) -> Option<&ThemeManifest> {
        self.index
            .get(id)
            .and_then(|&position| self.themes.get(position))
            .map(Arc::as_ref)
    }

    /// The default package, if the registry has one.
    pub fn default_theme(&self) -> Option<&ThemeManifest> {
        self.get(&self.default_id)
            .or_else(|| self.themes.first().map(Arc::as_ref))
    }

    /// Resolve `id` (or the default) through its precomputed `extends` chain.
    /// This is a map lookup plus an `Arc::clone`; no token map is cloned.
    pub fn resolve(&self, id: Option<&str>) -> Result<Arc<ResolvedTheme>, ThemeError> {
        let id = match id {
            Some(id) => id,
            None => self
                .default_theme()
                .ok_or_else(|| ThemeError::Unknown(format!("default theme `{}`", self.default_id)))?
                .id
                .as_str(),
        };
        match self.resolved.get(id) {
            Some(Ok(theme)) => Ok(Arc::clone(theme)),
            Some(Err(err)) => Err(err.clone()),
            None => Err(ThemeError::Unknown(id.to_owned())),
        }
    }

    /// Build-time chain walk. Returns an owned package because a child's token
    /// map must be independent of its parent's.
    fn resolve_chain(
        &self,
        theme: &ThemeManifest,
        seen: &mut BTreeSet<String>,
    ) -> Result<ResolvedTheme, ThemeError> {
        if !seen.insert(theme.id.clone()) {
            return Err(ThemeError::Cycle(theme.id.clone()));
        }
        if seen.len() > contract().limits.extends_depth {
            return Err(ThemeError::Invalid(format!(
                "`extends` chain is deeper than {}",
                contract().limits.extends_depth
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
        if tokens.len() > contract().limits.token_count {
            // A chain of legal packages must not resolve past the ceiling the
            // client guard enforces, or the boot payload would be rejected and
            // every consumer would render without a theme.
            return Err(ThemeError::Invalid(format!(
                "resolved theme declares more than {} tokens",
                contract().limits.token_count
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
            css: theme.css.clone(),
        })
    }
}
