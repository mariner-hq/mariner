# Appearance, themes & personas (MAR-149)

A theme is **one declarative package**: CSS token values plus a closed layout
vocabulary. Personas are built-in packages. The engine is ADR-089.

## Where packages live

- **Built-ins** — `themes/*.json`, embedded in the binary with `include_str!`
  (`mariner-dark`, `mariner-light`, `kid`, `grandparent`, `high-contrast`,
  `turtle`, `midnight-cinema`, `vaporwave`, `forest`, `paper`).
- **Uploads** — the `themes` table (`manifest_json` kept exactly as validated).
- **Selection** — the singleton `theme_state` row (`active_theme_id`).

The catalog is `GET /api/v1/themes`; the render-blocking boot payload is
`GET /api/v1/theme/boot.js`; admin import/activate/delete live under
`/api/v1/admin/themes/*`.

## Package format (schema 1)

```json
{
  "schema": 1,
  "id": "grandparent",
  "name": "Grandparent",
  "description": "Large type, high contrast, calm tiles.",
  "extends": "mariner-dark",
  "tokens": {
    "background": "#0a0a0b",
    "on-surface": "#ffffff",
    "accent-sea-glass": "#7fd3ff"
  },
  "layout": {
    "nav": "tiles",
    "navSet": "simple",
    "density": "spacious",
    "content": "boxed",
    "hero": "simple",
    "cards": "poster",
    "motion": "reduced",
    "chrome": "flat",
    "focus": "bold",
    "typeScale": "large"
  },
  "capabilities": { "showRatingText": true }
}
```

`extends` resolves once, recursively (cycles and unknown parents are rejected).
A standalone package can override a few tokens; layout/capabilities fall back to
the built-in defaults when omitted.

## Tokens vs layout roles

**Tokens** are paint/type values: colours, radii, typography
(family/size/leading/weight/tracking), gutters, focus colour, maritime/vignette
surfaces. They become `--theme-*` custom properties. `web/src/index.css`
declares every Tailwind utility against `var(--theme-*)`, so an override
repaints the UI without touching a component.

**Layout roles** own geometry and behaviour:

| Role | Values | Effect |
|---|---|---|
| `nav` | `rail`, `top`, `tiles`, `bottom` | navigation chrome + content offsets |
| `navSet` | `full`, `simple`, `kid` | destinations in the navigation |
| `density` | `compact`, `comfortable`, `spacious` | Tailwind `--spacing` |
| `content` | `wide`, `boxed` | page max width |
| `hero` | `cinema`, `simple`, `none` | home hero variant |
| `cards` | `poster`, `landscape` | poster card aspect |
| `motion` | `full`, `reduced` | global animation/transition reduction |
| `chrome` | `glass`, `flat` | shell translucency vs solid |
| `focus` | `subtle`, `bold` | focus ring width/offset |
| `typeScale` | `standard`, `large` | type-size multiplier + root size |

Layout-owned values (`spacing`, `content-max`, `focus-width`, `focus-offset`,
`type-scale-factor`, `shell-*`) are **not** accepted in a package's token map;
validation rejects them so a role can never be pinned by an inline token.

## Boot, no flash

`web/index.html` loads `/api/v1/theme/boot.js` in `<head>` before the module
script. The script resolves the package server-side, sets every `--theme-*`
variable and the `data-*` layout roles on `<html>` **before first paint**, then
exposes the manifest on `window.__MARINER_THEME__`. The SPA's `ThemeProvider`
reads that manifest and re-applies it idempotently. The response is
`no-store`, so an activation takes effect on the next load.

## Personas

`profile.kind` selects a built-in pack at boot:

| kind | package |
|---|---|
| `standard` | the server-wide active theme |
| `kid` | `kid` (bottom nav, bright cream/orange, simple hero, rating text hidden) |
| `grandparent` | `grandparent` (simple rail, large type, high contrast, no hero, reduced motion) |

If the persona pack is absent, the active theme is used. `capabilities` travels
with the package; `showRatingText: false` hides rating text on item/show detail
pages. Personas are still **not an authorization input** — access remains the
library grants plus the content maximum.

## Admin surface

`/admin/appearance` lists the catalog, imports a package, previews it live,
activates it, and deletes uploads. A preview goes through `ThemeProvider`, so
the shell nav/hero/density all change without activating; leaving the page (or
"Stop preview") restores the boot theme. Activation reloads the SPA so the boot
script paints the new package immediately. Built-in packages and the active
package cannot be deleted.

## Validation and security

- Server-side `parse_manifest` enforces schema 1, id/name/description limits,
  layout enums, safe token values (no `url(`, `expression(`, `@import`,
  `javascript:`), token-name syntax, and the layout-owned rejection. Uploads
  also resolve their `extends` chain before the write.
- Writes are admin-only and go through the WriteActor.
- Only CSS custom properties are written (the sanctioned design-system
  carve-out); no arbitrary component code or inline layout properties.

## Deferred

- **Power-CSS layer** — the ADR allows an admin-only, scoped, sanitized CSS
  file alongside a package. v1 is JSON-only: a robust scope/sanitizer needs a
  CSS parser and a contract version, so it is a separate follow-up.
- **Per-profile custom theme** — `kind` maps to persona packs today. A free
  per-profile theme selection (including a11y overrides) needs a profile
  column/API and a boot-time profile resolution; the boot route already reads
  the optional session and can grow that field without changing the client.
- **Theme marketplace** — built-ins + admin upload only.
- **Visual regression fixtures** — token parity is covered by
  `theme-package.test.ts`; screenshot fixtures for each built-in remain.
