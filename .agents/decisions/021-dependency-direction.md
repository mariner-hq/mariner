---
id: 021
title: "Dependency direction"
status: amended
area: process
date: 2026-10-04
enforced_by:
  - scripts/adr/guards/adr-021.sh
---

# ADR-021: Dependency direction

## Rule

Dependencies always point inward.

The workspace follows a strict dependency hierarchy:

```text
┌─────────────┐
│     API     │
└──────┬──────┘
       │
┌──────▼──────┐
│ Application │
│  Services   │
└──────┬──────┘
       │
┌──────▼──────┐
│   Domain    │
│    Core     │
└──────┬──────┘
       │
┌──────▼──────┐
│Repositories │
│ / Providers │
└─────────────┘
```

Rules:

- Outer layers may depend on inner layers.
- Inner layers must never depend on outer layers.
- `core` must not depend on HTTP, Axum, DTOs, or transport-specific types.
- API response/request DTOs never appear in `core`.
- Business logic must remain reusable outside HTTP (CLI, tests, future gRPC, etc.).

Any exception requires a dedicated ADR.

**Amendment (2026-10-03):** the coarse inner/outer layer rule above is
superseded by the explicit, machine-checked crate edge table in ADR-073.
The direction principle is unchanged; the edges are now enumerated and
verified by `scripts/check-crate-graph.sh`.

## Enforcement

- `scripts/adr/guards/adr-021.sh` — enforces this decision.
