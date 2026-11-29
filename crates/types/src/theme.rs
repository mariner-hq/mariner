//! Theme package vocabulary shared by the database, API, and web contract.
//!
//! These are interchange/persisted types: `themes.manifest_json` stores
//! `ThemeManifest` verbatim, and the boot payload is `ResolvedTheme`.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use utoipa::ToSchema;

/// A raw theme package as authored on disk. `layout` and `capabilities` are
/// optional so a package can inherit them through `extends`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, ToSchema)]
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
    /// Optional admin-only, sanitized power-CSS layer (scoped to the package).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub css: Option<String>,
}

/// The closed layout vocabulary. The enums make an invalid token a parse
/// error instead of a runtime string check.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum NavRole {
    Rail,
    Top,
    Tiles,
    Bottom,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum NavSet {
    #[default]
    Full,
    Simple,
    Kid,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum TargetSize {
    #[default]
    Standard,
    Large,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum Density {
    Compact,
    Comfortable,
    Spacious,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum ContentWidth {
    Wide,
    Boxed,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum HeroMode {
    Cinema,
    Simple,
    None,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum CardShape {
    Poster,
    Landscape,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum MotionMode {
    Full,
    Reduced,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum ChromeMode {
    Glass,
    Flat,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum FocusMode {
    Subtle,
    Bold,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum TypeScale {
    Standard,
    Large,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, ToSchema)]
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
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq, ToSchema)]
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
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ThemeCapabilities {
    pub show_rating_text: bool,
}

/// A partial capability set; missing values inherit from the parent package.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq, ToSchema)]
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
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedTheme {
    pub schema: u32,
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub tokens: BTreeMap<String, String>,
    pub layout: ThemeLayout,
    pub capabilities: ThemeCapabilities,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub css: Option<String>,
}

/// Where a package came from.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ThemeSource {
    Builtin,
    Upload,
}

/// List-page projection for the theme catalog.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, ToSchema)]
pub struct ThemeSummary {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub source: ThemeSource,
    pub active: bool,
}
