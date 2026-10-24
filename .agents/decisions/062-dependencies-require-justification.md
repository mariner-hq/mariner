---
id: 062
title: "Dependencies require justification"
status: accepted
area: process
date: 2026-10-04
enforced_by:
  - scripts/adr/guards/adr-062.sh
---

# ADR-062: Dependencies require justification

## Rule

Prefer the existing stack over adding another dependency.

Before adding a dependency, ask:

-   Does the existing stack already solve this?
-   Does the dependency materially reduce complexity?
-   Is it maintained?
-   Does it introduce meaningful bundle or runtime cost?
-   Does it create architectural coupling?

Do not add a library for trivial functionality that can be implemented
clearly with the existing stack.

## Enforcement

- `scripts/adr/guards/adr-062.sh` — enforces this decision.
