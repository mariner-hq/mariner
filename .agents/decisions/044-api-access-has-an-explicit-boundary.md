---
id: 044
title: "API access has an explicit boundary"
status: accepted
area: frontend
date: 2026-10-04
enforced_by:
  - scripts/adr/guards/adr-044.sh
---

# ADR-044: API access has an explicit boundary

## Rule

Components must not contain raw API transport logic.

### Rules

-   Do not call raw `fetch()` against application endpoints from
    components.
-   Do not hand-write API response interfaces when generated API types
    exist.
-   HTTP-specific configuration belongs in the API/client layer.
-   Feature hooks consume the structured client.
-   API DTOs should not leak transport concerns unnecessarily into
    presentation code.

The current structured client (`lib/client.ts`) is the preferred
application API surface. A raw `fetch` of a **media byte URL** (the remux
finalize probe in `use-remux-finalize.ts`) is not an application API call and
is the single allowed exception.

## Enforcement

- `scripts/adr/guards/adr-044.sh` — enforces this decision.
