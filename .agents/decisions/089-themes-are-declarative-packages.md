---
id: 089
title: "Themes are declarative token-and-layout packages"
status: accepted
area: frontend
date: 2026-11-28
enforced_by:
  - scripts/adr/guards/adr-089.sh
  - web/src/features/theming/__tests__/theme-package.test.ts
---

# ADR-089: Themes are declarative token-and-layout packages

## Rule

1. **One mechanism.** A theme is a single declarative package; a persona is a
   built-in package. There is no second rendering system for kids,
   grandparents, accessibility, or community themes. `profile.kind` may name
   a preset, but components never branch on it.
2. **Two layers.**
   - **Tokens** are CSS custom properties. Every visual constant in the
     token layer (`@theme inline` and the `:root` defaults) is declared as
     `var(--token)` with a `:root` default; a theme overrides the variable,
     never the utility. Fixed geometry utilities sanctioned by
     `designs/design-system.md` §8 → “Sanctioned CSS utilities” are the
     documented exception.
   - **Layout** is a closed, versioned vocabulary (`nav`, `navSet`,
     `targets`, `density`, `content`, `hero`, `cards`, `motion`, `chrome`,
     `focus`, `typeScale`). Components consume semantic variables and named
     utilities (`--shell-nav-width`, `--theme-content-max`,
     `--theme-spacing`), never per-theme components.
3. **Packages are data.** Built-ins live in `themes/*.json`; uploads are
   stored server-side and validated against the schema. No theme ships code.
4. **No arbitrary CSS from non-admins.** An admin-only, sanitized, scoped
   `theme.css` layer may accompany a package. It is prefixed under
   `html[data-theme="<id>"]`; `@import`, `url()`, `expression()`, and external
   references are rejected.
5. **The server resolves, the client applies.** Resolution is per-user
   `profiles.theme_id` → persona preset (`profile.kind`) → server default
   (`theme_state`), then any resolvable built-in if a saved/default id is
   stale. A render-blocking, same-origin `/api/v1/theme/boot.js` applies
   variables and `data-*` before first paint, so there is no flash.
6. **No per-theme components.** A new persona or theme is a new package, not
   a fork. The old `features/personas` shell code is deleted.

## Enforcement

- `scripts/adr/guards/adr-089.sh` — fails on literal tokens in the `@theme`
  block, per-persona shell code, and the known shell offset classes. Geometry
  outside that list is reviewed against `designs/design-system.md`; the guard
  does not claim to catch every literal value.
- `web/src/features/theming/__tests__/theme-package.test.ts` — schema
  round-trip and the built-in parity fixture.
- `crates/core/src/services/theme/mod.rs` tests — manifest validation,
  `extends` cycles, and the per-user/persona/default resolution order.

The power-CSS layer described in rule 4 is implemented as an optional `css`
string in the manifest. The server sanitizer strips comments, rejects at-rules,
URL/expression/escape/markup constructs, allows only paint/type properties and
`--theme-*` custom properties, and scopes every selector under
`html[data-theme="<id>"]`; the boot payload injects the sanitized copy.

## Consequences

- One package can change colour, type, density, nav placement, content width,
  hero/card shape, motion, and focus treatment without touching a component.
- Arbitrary DOM rearrangement is deliberately out of scope; the admin-only
  power-CSS layer is the escape hatch.
- Every new visual constant in the token layer must be a token. Hardcoded
  colours in components and one-off shell offsets are reviewed against the
  design system; the `adr-089` guard covers the enumerated regressions.
- `mariner-dark` is the parity fixture: extracting the theme must produce a
  pixel-identical default.

## Amendments

- 2026-11-28 — supersedes ADR-078's persona-only shell registry. The registry
  is kept as the seam and generalized from personas to all themes.
- 2026-11-28 — themes are per-user: `profiles.theme_id` overrides the persona
  preset and the server default; admins own the catalog and the system default.
  `navSet`/`targets` joined the layout vocabulary; the power-CSS layer was
  deferred at that point (implemented 2026-11-29).
- 2026-11-29 — the schema/limits/vocabulary live in one shared
  `themes/contract.json` embedded by Rust and imported by TypeScript. The
  catalog requires a session; boot resolution has a 1.5 s fallback to the
  embedded default; admins can disable the engine at
  `/api/v1/admin/themes/engine`, pinning everyone to that default.
