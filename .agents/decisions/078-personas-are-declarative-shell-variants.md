---
id: 078
title: "Personas are declarative shell variants, not forked components"
area: frontend
date: 2026-10-04
status: superseded
enforced_by:
  - scripts/adr/guards/adr-089.sh
---

# ADR-078: Personas are declarative shell variants, not forked components

## Rule

MAR-089 (grandparent) and MAR-081 (kid) render different shells from the
profile `kind` declared in ADR-072. An earlier attempt during MAR-155 forked
per-persona components (`KidShell`, `GrandparentShell`) and duplicated tokens,
then had to be reverted — it was unmaintainable. This ADR fixes the approach.

### Decision

1. **A persona is a `ShellVariant` config.** `SHELL_VARIANTS` in
   `web/src/features/personas/lib/shells.ts` maps each `PersonaKind` to a
   layout (`rail` | `tiles`), a nav set, and a `PersonaCapabilities` record.
   `AppShell` selects the variant and renders it; no component branches on the
   persona id.
2. **Capabilities, not ids.** Components read `usePersonaCapabilities()`
   (`canSeeRatingText`, `navDensity`, `forcedReadingMode`, `largeTargets`).
   An unknown/absent persona defaults to standard capabilities, so a
   component rendered outside the provider behaves as a standard profile.
3. **Visual deltas stay in CSS.** The active persona is `data-persona` on
   `<html>`; the grandparent's forced type scale / contrast live in
   `index.css` keyed on that attribute — never inline styles in components.
4. **`kind` remains non-authoritative.** It only changes rendering; access is
   still the library grants + the content ceiling (ADR-072 §4). The kid's
   over-limit PIN gate is the server-side session override (ADR-061).
5. **The registry is the seam for themes.** A future theme (MAR-149) is the
   same shape — a token pack + an optional shell variant — so community
   themes are additive. v1 ships built-in variants only (no marketplace).

### Deferred

- **Full community-theme marketplace** — the token layer is still the built-in
  dark theme; extracting swappable theme packs is the next step.
- **Fully simplified kid/grandparent home surfaces** — the shell and nav ship
  now; a distinct home layout is a follow-up.

## Enforcement

- Superseded by ADR-089. The current gate is
  `scripts/adr/guards/adr-089.sh`.

## Amendments

- 2026-11-28 — superseded by ADR-089. The persona-only registry is
  generalized to all theme packages; the per-persona shell code is deleted.
