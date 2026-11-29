//! The render-blocking boot payload rendered to JavaScript.
//!
//! The script is a pure function of a resolved package plus the engine state,
//! so the service can cache the rendered string and the API layer only has to
//! attach headers. Keeping it here (next to resolution) means one owner for
//! "what the client applies before first paint".

use super::{ResolvedTheme, ThemeError};

/// Render the dependency-free, idempotent boot script: set every token, stamp
/// the layout roles, expose the manifest, nothing else. The `typeScale`
/// dataset key maps to `data-type-scale`.
pub(crate) fn render_boot_script(
    theme: &ResolvedTheme,
    engine_enabled: bool,
) -> Result<String, ThemeError> {
    let payload = serde_json::to_string(theme)
        .map_err(|err| ThemeError::Invalid(format!("serialize resolved theme: {err}")))?
        // JSON is valid JS since ES2019, but escaping these two separators
        // keeps the payload safe for older parsers too.
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029");

    Ok(format!(
        "(function(){{var t={payload};var r=document.documentElement;\
         r.dataset.theme=t.id;r.dataset.colorScheme=t.tokens['color-scheme']||'dark';\
         r.style.colorScheme=t.tokens['color-scheme']||'dark';\
         r.dataset.nav=t.layout.nav;r.dataset.navSet=t.layout.navSet;\
         r.dataset.targets=t.layout.targets;\
         r.dataset.density=t.layout.density;\
         r.dataset.content=t.layout.content;r.dataset.hero=t.layout.hero;\
         r.dataset.cards=t.layout.cards;r.dataset.motion=t.layout.motion;\
         r.dataset.chrome=t.layout.chrome;r.dataset.focus=t.layout.focus;\
         r.dataset.typeScale=t.layout.typeScale;\
         for(var k in t.tokens){{if(Object.prototype.hasOwnProperty.call(t.tokens,k)){{\
         r.style.setProperty('--theme-'+k,t.tokens[k]);}}}}\
         var p=document.getElementById('theme-power-css');\
         if(t.css){{if(!p){{p=document.createElement('style');p.id='theme-power-css';document.head.appendChild(p);}}p.textContent=t.css;}}\
         else if(p){{p.remove();}}\
         window.__MARINER_THEME_ENGINE__={engine_enabled};\
         window.__MARINER_THEME__=t;}})();"
    ))
}
