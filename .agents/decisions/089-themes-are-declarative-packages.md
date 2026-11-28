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
   - **Tokens** are CSS custom properties. Every visual constant in
     `web/src/index.css` is declared as `var(--token)` with a `:root` default;
     a theme overrides the variable, never the utility.
   - **Layout** is a closed, versioned vocabulary (`nav`, `navPosition`,
     `density`, `content`, `hero`, `cards`, `motion`, `chrome`, `focus`,
     `typeScale`). Components consume semantic variables and named utilities
     (`--shell-nav-width`, `--content-max`, `--card-min`, `--grid-gap`), never
     per-theme components.
3. **Packages are data.** Built-ins live in `themes/*.json`; uploads are
   stored server-side and validated against the schema. No theme ships code.
4. **No arbitrary CSS from non-admins.** An admin-only, sanitized, scoped
   `theme.css` layer may accompany a package. It is prefixed under
   `html[data-theme="<id>"]`; `@import`, `url()`, `expression()`, and external
   references are rejected.
5. **The server resolves, the client applies.** Resolution is profile
   override → persona preset → server default. A render-blocking, same-origin
   `/api/v1/theme/boot.js` applies variables and `data-*` before first paint,
   so there is no flash.
6. **No per-theme components.** A new persona or theme is a new package, not
   a fork. The old `features/personas` shell code is deleted.

## Enforcement

- `scripts/adr/guards/adr-089.sh` — fails on literal tokens in the `@theme`
  block, per-persona shell code, and unvalidated theme assets.
- `web/src/features/theming/__tests__/theme-package.test.ts` — schema
  round-trip and the built-in parity fixture.

The token/geometry gate landed with Phase 0; the loader/parity test landed
with Phase 1.

## Consequences

- One package can change colour, type, density, nav placement, content width,
  hero/card shape, motion, and focus treatment without touching a component.
- Arbitrary DOM rearrangement is deliberately out of scope; the admin-only
  power-CSS layer is the escape hatch.
- Every new visual constant must be a token. Hardcoded colours and one-off
  layout offsets fail the guard.
- `mariner-dark` is the parity fixture: extracting the theme must produce a
  pixel-identical default.

## Amendments

- 2026-11-28 — supersedes ADR-078's persona-only shell registry. The registry
  is kept as the seam and generalized from personas to all themes.
