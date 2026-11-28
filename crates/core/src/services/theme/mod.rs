//! Theme packages: declarative token and layout manifests.
//!
//! A theme is one declarative manifest: CSS token values plus a closed set of
//! layout roles. Built-ins are embedded from `themes/*.json`, so the binary
//! has no runtime file dependency; uploaded packages will use the same
//! registry when persistence lands.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use thiserror::Error;

/// The manifest schema this binary understands. A package with a newer schema
/// fails loudly instead of half-rendering.
pub const THEME_SCHEMA_VERSION: u32 = 1;

/// The appearance used when no profile/theme has been selected.
pub const DEFAULT_THEME_ID: &str = "mariner-dark";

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
    pub layout: Option<ThemeLayout>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capabilities: Option<ThemeCapabilities>,
}

/// The closed layout vocabulary. Values are enums in the frontend schema; the
/// server keeps them as strings so a future role can ship without a Rust
/// release (the client validates what it can render).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ThemeLayout {
    pub nav: String,
    pub density: String,
    pub content: String,
    pub hero: String,
    pub cards: String,
    pub motion: String,
    pub chrome: String,
    pub focus: String,
    pub type_scale: String,
}

impl Default for ThemeLayout {
    fn default() -> Self {
        Self {
            nav: "rail".to_owned(),
            density: "comfortable".to_owned(),
            content: "wide".to_owned(),
            hero: "cinema".to_owned(),
            cards: "poster".to_owned(),
            motion: "full".to_owned(),
            chrome: "glass".to_owned(),
            focus: "subtle".to_owned(),
            type_scale: "standard".to_owned(),
        }
    }
}

/// Presentation policy that travels with a persona package. Access control
/// never depends on this (it is appearance, not authorization).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ThemeCapabilities {
    pub show_rating_text: bool,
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

/// List-page projection for the read-only theme catalog.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ThemeSummary {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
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
}

/// In-process registry of theme packages. Phase 1 holds built-ins only; the
/// upload path will register custom packages here.
#[derive(Debug, Clone)]
pub struct ThemeRegistry {
    themes: Vec<ThemeManifest>,
    default_id: String,
}

impl ThemeRegistry {
    /// Parse the embedded built-ins. Used by tests and by [`Self::builtin`].
    pub fn try_builtin() -> Result<Self, ThemeError> {
        let theme = parse_manifest(MARINER_DARK)?;
        let default_id = DEFAULT_THEME_ID.to_owned();
        if theme.id != default_id {
            return Err(ThemeError::Invalid(format!(
                "default theme id `{default_id}` missing (found `{}`)",
                theme.id
            )));
        }
        Ok(Self {
            themes: vec![theme],
            default_id,
        })
    }

    /// Startup constructor: a checked-in manifest that fails to parse is a
    /// build invariant violation, so fail fast rather than serve a broken UI.
    pub fn builtin() -> Self {
        Self::try_builtin().unwrap_or_else(|err| panic!("invalid built-in theme manifest: {err}"))
    }

    /// Every registered package, in declaration order.
    pub fn list(&self) -> &[ThemeManifest] {
        &self.themes
    }

    /// One package by id.
    pub fn get(&self, id: &str) -> Option<&ThemeManifest> {
        self.themes.iter().find(|theme| theme.id == id)
    }

    /// The default package. The registry is constructed non-empty (built-ins
    /// are embedded; uploads are additive), so the fallback cannot be reached
    /// in practice.
    pub fn default_theme(&self) -> &ThemeManifest {
        self.get(&self.default_id)
            .or_else(|| self.themes.first())
            .unwrap_or_else(|| panic!("theme registry is empty"))
    }

    /// Resolve `id` (or the default) through its `extends` chain.
    pub fn resolve(&self, id: Option<&str>) -> Result<ResolvedTheme, ThemeError> {
        let start = match id {
            Some(id) => self
                .get(id)
                .ok_or_else(|| ThemeError::Unknown(id.to_owned()))?,
            None => self.default_theme(),
        };
        self.resolve_chain(start, &mut BTreeSet::new())
    }

    /// List-page summaries.
    pub fn summaries(&self) -> Vec<ThemeSummary> {
        self.themes
            .iter()
            .map(|theme| ThemeSummary {
                id: theme.id.clone(),
                name: theme.name.clone(),
                description: theme.description.clone(),
            })
            .collect()
    }

    fn resolve_chain(
        &self,
        theme: &ThemeManifest,
        seen: &mut BTreeSet<String>,
    ) -> Result<ResolvedTheme, ThemeError> {
        if !seen.insert(theme.id.clone()) {
            return Err(ThemeError::Cycle(theme.id.clone()));
        }

        let (mut tokens, mut layout, mut capabilities) = match theme.extends.as_deref() {
            Some(parent_id) => {
                let parent = self
                    .get(parent_id)
                    .ok_or_else(|| ThemeError::UnknownParent {
                        child: theme.id.clone(),
                        parent: parent_id.to_owned(),
                    })?;
                let resolved = self.resolve_chain(parent, seen)?;
                (resolved.tokens, resolved.layout, resolved.capabilities)
            }
            None => (
                BTreeMap::new(),
                ThemeLayout::default(),
                ThemeCapabilities::default(),
            ),
        };

        tokens.extend(theme.tokens.clone());
        if let Some(child_layout) = &theme.layout {
            layout = child_layout.clone();
        }
        if let Some(child_capabilities) = &theme.capabilities {
            capabilities = child_capabilities.clone();
        }

        Ok(ResolvedTheme {
            schema: theme.schema,
            id: theme.id.clone(),
            name: theme.name.clone(),
            description: theme.description.clone(),
            tokens,
            layout,
            capabilities,
        })
    }
}

fn parse_manifest(raw: &str) -> Result<ThemeManifest, ThemeError> {
    let manifest: ThemeManifest =
        serde_json::from_str(raw).map_err(|err| ThemeError::Invalid(err.to_string()))?;
    if manifest.schema != THEME_SCHEMA_VERSION {
        return Err(ThemeError::UnsupportedSchema {
            found: manifest.schema,
            expected: THEME_SCHEMA_VERSION,
        });
    }
    if manifest.id.trim().is_empty() {
        return Err(ThemeError::Invalid("id must not be empty".to_owned()));
    }
    if manifest.name.trim().is_empty() {
        return Err(ThemeError::Invalid("name must not be empty".to_owned()));
    }
    if manifest.extends.as_deref() == Some(manifest.id.as_str()) {
        return Err(ThemeError::Cycle(manifest.id));
    }
    for key in manifest.tokens.keys() {
        if LAYOUT_OWNED_TOKENS.contains(&key.as_str()) || key.starts_with("shell-") {
            return Err(ThemeError::Invalid(format!(
                "token `{key}` is layout-owned; use the layout role"
            )));
        }
    }
    Ok(manifest)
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
        let registry = ThemeRegistry::try_builtin().expect("built-in theme must parse");
        let theme = registry.default_theme();
        assert_eq!(theme.id, DEFAULT_THEME_ID);
        assert_eq!(theme.schema, THEME_SCHEMA_VERSION);
        assert!(theme.tokens.len() > 100, "every token must be declared");
        assert!(theme.layout.is_some());
    }

    #[test]
    fn resolve_defaults_to_the_default_package() {
        let registry = ThemeRegistry::try_builtin().expect("built-in theme must parse");
        let resolved = registry.resolve(None).expect("default resolves");
        assert_eq!(resolved.id, DEFAULT_THEME_ID);
        assert_eq!(resolved.layout.nav, "rail");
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
        let mut child = manifest("child", Some("parent"), &[("accent", "#fff")]);
        child.layout = Some(ThemeLayout {
            nav: "tiles".to_owned(),
            ..ThemeLayout::default()
        });
        let registry = registry_with(vec![
            manifest("parent", None, &[("accent", "#000"), ("bg", "#111")]),
            child,
        ]);

        let resolved = registry.resolve(Some("child")).expect("resolves");
        assert_eq!(
            resolved.tokens.get("accent").map(String::as_str),
            Some("#fff")
        );
        assert_eq!(resolved.tokens.get("bg").map(String::as_str), Some("#111"));
        assert_eq!(resolved.layout.nav, "tiles");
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
    fn summaries_list_the_catalog() {
        let registry = ThemeRegistry::try_builtin().expect("built-in theme must parse");
        let summaries = registry.summaries();
        assert_eq!(summaries.len(), 1);
        assert_eq!(summaries[0].id, DEFAULT_THEME_ID);
    }

    #[test]
    fn rejects_layout_owned_tokens() {
        let raw = r#"{"schema":1,"id":"x","name":"X","tokens":{"spacing":"0.3rem"}}"#;
        assert!(matches!(parse_manifest(raw), Err(ThemeError::Invalid(_))));

        let raw = r#"{"schema":1,"id":"x","name":"X","tokens":{"shell-main-top":"9rem"}}"#;
        assert!(matches!(parse_manifest(raw), Err(ThemeError::Invalid(_))));
    }
}
