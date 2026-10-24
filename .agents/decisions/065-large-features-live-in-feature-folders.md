---
id: 065
title: "Large features live in feature folders"
area: frontend
date: 2026-10-04
status: policy
enforced_by: []
---

# ADR-065: Large features live in feature folders

## Rule

A feature that grows beyond a handful of files (components + hooks +
domain logic) lives under `web/src/features/<name>/` instead of
scattering across the global `src/hooks/` and `src/lib/` directories.

### Rules

-   The folder mirrors the feature's shape:
    `features/player/components/`, `features/player/hooks/`,
    `features/player/lib/`, `features/player/__tests__/`.
-   Entry points — the provider and the route page — sit at the folder
    root.
-   The global `src/hooks/` and `src/lib/` hold only code shared by more
    than one feature, or genuinely reusable utilities.
-   File-naming rules from ADR-031 apply unchanged inside the folder.

### Rationale

The player grew to ~35 implementation files held together by
`use-player-*` / `player-*` prefixes — a naming convention standing in
for a missing module boundary (ADR-059: a feature is not shared
infrastructure). A feature folder colocates the implementation, makes
the feature's footprint visible at a glance, and keeps the global
directories unambiguous (React colocation guidance).

## Enforcement

- Not machine-enforced — this is a binding judgment rule (`status: policy`). The strict-professor review skill checks it; there is no CI gate.
