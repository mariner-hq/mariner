//! Theme package vocabulary shared by the database, API and web contract.
//! `themes.manifest_json` stores `ThemeManifest` verbatim and the boot payload is
//! `ResolvedTheme`.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use utoipa::ToSchema;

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
}

/// The closed layout vocabulary: an invalid token is a parse error rather than a
/// runtime string check.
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
            nav: NavRole::Top,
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

/// Presentation policy applied by profile kind. Access control
/// never depends on this (it is appearance, not authorization).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, ToSchema)]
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

/// A package after `extends` is resolved: concrete tokens, layout and
/// capabilities, as the boot payload consumes it.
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
