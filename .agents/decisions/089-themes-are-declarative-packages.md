---
id: 089
title: "Themes are declarative colour palettes"
status: accepted
area: frontend
date: 2026-11-28
enforced_by:
  - scripts/adr/guards/adr-089.sh
  - web/src/features/theming/__tests__/theme-package.test.ts
---

# ADR-089: Themes are declarative colour palettes

## Rule

1. A theme changes only colours. Built-ins and uploads share the same
   `themes/contract.json` palette keys, validation and `extends` resolution.
   No package may declare layout, capabilities, typography, geometry or CSS.
2. The application owns the shell, typography, motion and focus behaviour.
   The boot payload includes these defaults separately from palette tokens.
   Changing palettes must never hide content or move controls. Profile policy
   restricts kid navigation and hides rating text regardless of palette.
3. Use runtime variables in `@theme inline` and centralised shell offsets.
   The default palette mirrors the palette subset of `:root`. Components
   consume semantic tokens, never package ids.
4. The server resolves a profile selection, then the kid preset if applicable,
   then the server default. The same-origin render-blocking boot script applies
   the result before first paint. Admin previews preserve profile policy.

## Enforcement

- `scripts/adr/guards/adr-089.sh` — fails on literal tokens in the `@theme`
  block, per-persona shell code, and the known shell offset classes. Geometry
  outside that list is reviewed against `designs/design-system.md`; the guard
  does not claim to catch every literal value.
- `web/src/features/theming/__tests__/theme-package.test.ts` — schema
  round-trip and the built-in parity fixture.
- `crates/core/src/services/theme/mod.rs` tests — manifest validation,
  `extends` cycles, and the per-user/persona/default resolution order.

## Consequences

Palettes are interchangeable across profiles. An author cannot ship a
different interface through a colour preference. Users choose Easy Reading
independently, and the OS reduced-motion preference remains authoritative.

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
- 2026-12-15 — Hearth replaces package layout and power CSS with a palette
  contract. The Grandparent profile follows the server default; its separate
  package is removed.
