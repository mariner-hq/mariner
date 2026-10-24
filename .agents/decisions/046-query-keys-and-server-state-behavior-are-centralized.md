---
id: 046
title: "Query keys and server-state behavior are centralized"
status: accepted
area: frontend
date: 2026-10-04
enforced_by:
  - scripts/adr/guards/adr-046.sh
---

# ADR-046: Query keys and server-state behavior are centralized

## Rule

TanStack Query usage follows consistent domain boundaries.

### Rules

-   Query keys are defined through shared helpers in
    `lib/query-keys.ts`.
-   Data access is exposed through domain-oriented hooks.
-   Mutations invalidate the exact queries whose data may have changed.
-   The SSE event stream has one dedicated integration point rather than
    scattered `EventSource` instances.
-   Do not create a second cache for the same server data.

Optimize cache behavior only when there is a demonstrated need.

## Enforcement

- `scripts/adr/guards/adr-046.sh` — enforces this decision.
