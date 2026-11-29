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
    let mut manifest: ThemeManifest =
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
    if let Some(css) = manifest.css.as_deref() {
        manifest.css = Some(sanitize_css(css, &manifest.id)?);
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

/// Paint/type properties the admin power-CSS layer may set. Layout, content,
/// animation, and URL-bearing properties are deliberately excluded.
const SAFE_CSS_PROPERTIES: [&str; 24] = [
    "color",
    "background",
    "background-color",
    "background-image",
    "border",
    "border-color",
    "border-width",
    "border-style",
    "border-radius",
    "box-shadow",
    "text-shadow",
    "font",
    "font-family",
    "font-size",
    "font-weight",
    "font-style",
    "line-height",
    "letter-spacing",
    "text-transform",
    "text-decoration",
    "opacity",
    "filter",
    "backdrop-filter",
    "accent-color",
];

/// Scope and sanitize the optional admin CSS layer.
///
/// The layer has no at-rules, no external references, no escapes, and only
/// paint/type properties; every selector is prefixed with
/// `html[data-theme="<id>"]` so a package cannot style the login page or
/// another theme's markup.
pub fn sanitize_css(css: &str, id: &str) -> Result<String, ThemeError> {
    if css.len() > contract().limits.css_bytes {
        return Err(ThemeError::Invalid(format!(
            "css must be at most {} bytes",
            contract().limits.css_bytes
        )));
    }
    let source = strip_css_comments(css)?;
    let lower = source.to_ascii_lowercase();
    for part in [
        "@",
        "url(",
        "expression(",
        "javascript:",
        "behavior:",
        "-moz-binding",
        "image-set(",
        "//",
        "\\",
        "<",
        ">",
    ] {
        if lower.contains(part) {
            return Err(ThemeError::Invalid(format!(
                "css contains a forbidden construct: {part}"
            )));
        }
    }

    let mut out = String::new();
    let mut rest = source.as_str();
    loop {
        rest = rest.trim_start();
        if rest.is_empty() {
            break;
        }
        let open = rest
            .find('{')
            .ok_or_else(|| ThemeError::Invalid("css rule is missing `{`".to_owned()))?;
        let selector = rest[..open].trim();
        if selector.is_empty() || selector.contains(['}', ';']) {
            return Err(ThemeError::Invalid("css selector is empty".to_owned()));
        }
        let close = rest[open + 1..]
            .find('}')
            .ok_or_else(|| ThemeError::Invalid("css rule is missing `}`".to_owned()))?
            + open
            + 1;
        let body = &rest[open + 1..close];
        if body.contains('{') {
            return Err(ThemeError::Invalid(
                "nested css rules are not supported".to_owned(),
            ));
        }

        let mut declarations = String::new();
        for declaration in body.split(';') {
            let declaration = declaration.trim();
            if declaration.is_empty() {
                continue;
            }
            let (property, value) = declaration.split_once(':').ok_or_else(|| {
                ThemeError::Invalid(format!("css declaration has no value: {declaration}"))
            })?;
            let property = property.trim().to_ascii_lowercase();
            let value = value.trim();
            let allowed =
                property.starts_with("--") || SAFE_CSS_PROPERTIES.contains(&property.as_str());
            if !allowed {
                return Err(ThemeError::Invalid(format!(
                    "css property is not allowed: {property}"
                )));
            }
            if value.is_empty() || value.contains(['{', '}', ';', '<', '>', '\\']) {
                return Err(ThemeError::Invalid(format!(
                    "css value is not allowed: {property}"
                )));
            }
            declarations.push_str(&format!("{property}:{value};"));
        }
        if declarations.is_empty() {
            return Err(ThemeError::Invalid(
                "css rule has no declarations".to_owned(),
            ));
        }

        let mut scoped = Vec::new();
        for part in selector.split(',') {
            scoped.push(scope_selector(part.trim(), id)?);
        }
        out.push_str(&scoped.join(","));
        out.push('{');
        out.push_str(&declarations);
        out.push('}');
        rest = &rest[close + 1..];
    }
    if out.len() > contract().limits.css_bytes {
        return Err(ThemeError::Invalid(
            "scoped css exceeds the size limit".to_owned(),
        ));
    }
    Ok(out)
}

fn scope_selector(selector: &str, id: &str) -> Result<String, ThemeError> {
    if selector.is_empty() {
        return Err(ThemeError::Invalid("css selector is empty".to_owned()));
    }
    let allowed = selector.chars().all(|c| {
        c.is_alphanumeric()
            || matches!(
                c,
                ' ' | '\t'
                    | '\n'
                    | '-'
                    | '_'
                    | '.'
                    | '#'
                    | ':'
                    | '['
                    | ']'
                    | '='
                    | '"'
                    | '\''
                    | '*'
                    | '>'
                    | '+'
                    | '~'
                    | '('
                    | ')'
                    | '%'
            )
    });
    if !allowed {
        return Err(ThemeError::Invalid(format!(
            "css selector is not allowed: {selector}"
        )));
    }
    let scope = format!("html[data-theme=\"{id}\"]");
    if selector.starts_with(&scope) {
        return Ok(selector.to_owned());
    }
    if selector == "html" || selector == ":root" {
        Ok(scope)
    } else {
        Ok(format!("{scope} {selector}"))
    }
}

fn strip_css_comments(css: &str) -> Result<String, ThemeError> {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let end = after
            .find("*/")
            .ok_or_else(|| ThemeError::Invalid("unterminated css comment".to_owned()))?;
        out.push(' ');
        rest = &after[end + 2..];
    }
    out.push_str(rest);
    Ok(out)
}
