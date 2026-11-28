//! Manifest parsing and validation.

use super::{contract, ThemeError, ThemeManifest};
use serde_json;

/// Parse and validate a theme package. Public because uploaded manifests and
/// embedded built-ins go through the same gate.
pub fn parse_manifest(raw: &str) -> Result<ThemeManifest, ThemeError> {
    if raw.len() > contract().limits.manifest_bytes {
        return Err(ThemeError::Invalid(format!(
            "manifest must be at most {} bytes",
            contract().limits.manifest_bytes
        )));
    }
    let manifest: ThemeManifest =
        serde_json::from_str(raw).map_err(|err| ThemeError::Invalid(err.to_string()))?;
    if manifest.schema != contract().schema {
        return Err(ThemeError::UnsupportedSchema {
            found: manifest.schema,
            expected: contract().schema,
        });
    }
    if !is_valid_id(&manifest.id) || manifest.id.len() > contract().limits.id_bytes {
        return Err(ThemeError::Invalid(format!(
            "id must match ^[a-z0-9][a-z0-9-]*$ and be at most {} bytes",
            contract().limits.id_bytes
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
        if !is_valid_id(parent) || parent.len() > contract().limits.id_bytes {
            return Err(ThemeError::Invalid(format!(
                "extends `{parent}` is not a valid theme id"
            )));
        }
        if parent == manifest.id {
            return Err(ThemeError::Cycle(manifest.id));
        }
    }
    if manifest.tokens.len() > contract().limits.token_count {
        return Err(ThemeError::Invalid(format!(
            "a theme may declare at most {} tokens",
            contract().limits.token_count
        )));
    }
    for (key, value) in &manifest.tokens {
        if !is_valid_token_key(key) || key.len() > contract().limits.token_key_bytes {
            return Err(ThemeError::Invalid(format!(
                "invalid token name: {key} (max {} bytes)",
                contract().limits.token_key_bytes
            )));
        }
        if contract()
            .layout_owned_tokens
            .iter()
            .any(|owned| owned == key)
            || key.starts_with("shell-")
        {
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
    if value.is_empty() || value.len() > contract().limits.token_value_bytes {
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
    !contract()
        .forbidden_value_parts
        .iter()
        .any(|part| lower.contains(part))
}
