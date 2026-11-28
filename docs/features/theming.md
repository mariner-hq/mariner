# Appearance, themes & personas (MAR-149)

A theme is **one declarative package**: CSS token values plus a closed layout
vocabulary. Personas are built-in packages. The engine is ADR-089.

## Where packages live

- **Built-ins** — `themes/*.json`, embedded in the binary with `include_str!`
  (`mariner-dark`, `mariner-light`, `kid`, `grandparent`, `high-contrast`,
  `turtle`, `midnight-cinema`, `vaporwave`, `forest`, `paper`).
- **Uploads** — the `themes` table (`manifest_json` kept exactly as validated).
- **Selection** — the singleton `theme_state` row (`active_theme_id`) is the
  admin-controlled system default; each profile may override it with
  `profiles.theme_id` (see [Per-user selection](#per-user-selection)).

The catalog is `GET /api/v1/themes`; the render-blocking boot payload is
`GET /api/v1/theme/boot.js`; the user's own choice is `PUT /api/v1/me/theme`;
admin import/activate/delete live under `/api/v1/admin/themes/*`.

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
    "nav": "rail",
    "navSet": "simple",
    "targets": "large",
    "density": "spacious",
    "content": "boxed",
    "hero": "none",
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
A child package may declare a partial `layout`/`capabilities`; each omitted role
inherits from the parent (or the defaults for a root package), matching the
client preview resolver exactly.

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
| `targets` | `standard`, `large` | tap-target size (bottom nav) |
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

## Per-user selection

Every user chooses their own theme from the admin-owned catalog
(`PUT /api/v1/me/theme`, `theme_id` or `null`). Resolution at boot is:

1. `profiles.theme_id` — the user's selection.
2. Persona preset — `profile.kind` → `kid` / `grandparent`.
3. System default — `theme_state.active_theme_id` (admin-controlled).

A stale/deleted saved id falls back to the next level and never fails the
public boot route. Persona policy still applies: a `kid` profile cannot
re-enable rating text by picking a different package (`showRatingText` is
forced off for `kid` regardless of the selected theme).

```bash
# choose
curl -X PUT /api/v1/me/theme -H 'content-type: application/json' \
  -d '{"theme_id":"mariner-light"}'
# follow the system default
curl -X PUT /api/v1/me/theme -H 'content-type: application/json' \
  -d '{"theme_id":null}'
```

The profile page exposes the picker; the admin Appearance page remains the
catalog/system-default manager (import / activate / delete).

## Boot, no flash

`web/index.html` loads `/api/v1/theme/boot.js` in `<body>` immediately before
the SPA module, so the parser discovers the module and preloads in `<head>` in
parallel. The script resolves the package server-side, sets every `--theme-*`
variable and the `data-*` layout roles on `<html>` **before first paint**, then
exposes the manifest on `window.__MARINER_THEME__`. The SPA's `ThemeProvider`
reads that manifest and re-applies it only when a preview needs restoring. The
response is `no-store` with `Vary: Cookie`, so an activation takes effect on the
next load.

## Personas

`profile.theme_id` selects a package first. Without it, `profile.kind` selects
a built-in pack at boot:

| kind | package |
|---|---|
| `standard` | the server-wide active theme |
| `kid` | `kid` (bottom nav, bright cream/orange, simple hero, rating text hidden) |
| `grandparent` | `grandparent` (simple rail, large type, high contrast, no hero, reduced motion) |

If the persona pack is absent, the active theme is used. A stale user selection
falls back to the same chain. `capabilities` travels with the package; the
`kid` persona's `showRatingText: false` is enforced as policy regardless of the
selected theme.

## Admin surface

`/admin/appearance` lists the catalog, imports a package, previews it live,
activates it, and deletes uploads. A preview goes through `ThemeProvider`, so
the shell nav/hero/density all change without activating; leaving the page (or
"Stop preview") restores the boot theme. Activation reloads the SPA so the boot
script paints the new package immediately. Built-in packages and the active
package cannot be deleted.

## Validation and security

- Server-side `parse_manifest` enforces schema 1, a 64 KiB manifest bound,
  id/name/description/token-key length caps, layout enums, safe token values
  (no `url(`, `expression(`, `@import`, `javascript:`, `image-set(` or `//`),
  token-name syntax, and the layout-owned rejection. Uploads also resolve their
  `extends` chain before the write.
- Writes are admin-only and go through the WriteActor.
- Only CSS custom properties are written (the sanctioned design-system
  carve-out); no arbitrary component code or inline layout properties.

## Deferred

- **Power-CSS layer** — the ADR allows an admin-only, scoped, sanitized CSS
  file alongside a package. v1 is JSON-only: a robust scope/sanitizer needs a
  CSS parser and a contract version, so it is a separate follow-up.
- **Theme marketplace** — built-ins + admin upload only.
- **Visual regression fixtures** — token parity is covered by
  `theme-package.test.ts`; screenshot fixtures for each built-in remain.
