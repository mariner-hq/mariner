---
id: 051
title: "User-facing strings have a single boundary"
area: frontend
date: 2026-10-04
status: amended
enforced_by:
  - scripts/adr/guards/adr-051.sh
---

# ADR-051: User-facing strings have a single boundary

## Rule

User-facing copy should be easy to locate and replace when
internationalization is introduced.

### Rules

-   User-facing strings belong in the existing strings module rather
    than being scattered through JSX.
-   Do not concatenate user-facing sentences manually when interpolation
    can preserve translation flexibility.
-   Use `Intl` for dates, numbers, and relative-time formatting.
-   Do not introduce an i18n framework until there is a concrete need
    for one.

This rule prepares the codebase for i18n without prematurely introducing
an i18n architecture.

## Enforcement

- `scripts/adr/guards/adr-051.sh` — verifies the strings boundary rules are wired; `scripts/verify/web-lint.sh` — user-facing JSX literals must use the strings module (react/jsx-no-literals).

## Amendments

- 2026-12-16 — the concrete i18n need arrived: locale bundles live under
  `web/src/lib/i18n/` and are merged behind the same `strings` module boundary
  with English fallback; no external i18n framework or scattered literals were
  introduced.
- 2026-12-16 — every shipped locale must implement the full English catalog.
  English fallback applies to locale selection only, never to missing keys.
