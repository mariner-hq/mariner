---
id: 002
title: "Web framework -- Axum"
status: accepted
area: backend
date: 2026-10-04
enforced_by:
  - scripts/adr/guards/adr-002.sh
---

# ADR-002: Web framework -- Axum

## Rule

Chosen over Actix-web for tighter tokio/tower integration (needed for
streaming middleware and range-request handling) and a smaller macro
surface area to reason about. Revisit only via a new ADR, not ad hoc
inside a task.

## Enforcement

- `scripts/adr/guards/adr-002.sh` — enforces this decision.
