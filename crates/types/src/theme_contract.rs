//! The single cross-language theme contract.
//!
//! The JSON file is imported by the web client and embedded here, so the
//! default package, schema version, limits, layout vocabulary, layout-owned
//! tokens, and forbidden token fragments cannot drift between Rust and
//! TypeScript.

use serde::Deserialize;
use std::collections::BTreeMap;
use std::sync::OnceLock;

/// Machine limits enforced by both validators.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ThemeLimits {
    pub manifest_bytes: usize,
    pub id_bytes: usize,
    pub token_key_bytes: usize,
    pub token_count: usize,
    pub token_value_bytes: usize,
    pub extends_depth: usize,
    pub import_body_bytes: usize,
    pub css_bytes: usize,
}

/// The checked-in theme contract (see `themes/contract.json`).
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ThemeContract {
    pub schema: u32,
    pub default_id: String,
    pub limits: ThemeLimits,
    pub layout_roles: Vec<String>,
    pub layout_owned_tokens: Vec<String>,
    pub forbidden_value_parts: Vec<String>,
    pub enums: BTreeMap<String, Vec<String>>,
}

const CONTRACT_JSON: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../themes/contract.json"
));

/// The parsed contract. Checked-in data, parsed once at first use.
///
/// The parse is invariant-guarded: `themes/contract.json` is embedded at
/// compile time and covered by `contract_json_parses`; a failure here means the
/// binary's embedded data is corrupt, and failing fast is safer than running
/// with empty limits.
#[allow(clippy::panic)]
pub fn contract() -> &'static ThemeContract {
    static CONTRACT: OnceLock<ThemeContract> = OnceLock::new();
    CONTRACT.get_or_init(|| {
        serde_json::from_str(CONTRACT_JSON)
            .unwrap_or_else(|err| panic!("invalid theme contract: {err}"))
    })
}

/// The default package id (`mariner-dark`).
pub fn default_theme_id() -> &'static str {
    &contract().default_id
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contract_json_parses() {
        let parsed: ThemeContract =
            serde_json::from_str(CONTRACT_JSON).expect("checked-in theme contract must parse");
        assert!(parsed.schema > 0);
        assert!(!parsed.default_id.is_empty());
    }
}
