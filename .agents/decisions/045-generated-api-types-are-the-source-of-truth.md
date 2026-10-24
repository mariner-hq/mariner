---
id: 045
title: "Generated API types are the source of truth"
status: accepted
area: frontend
date: 2026-10-04
enforced_by:
  - scripts/verify/openapi-drift.sh
  - scripts/adr/guards/adr-045.sh
---

# ADR-045: Generated API types are the source of truth

## Rule

Backend API contracts are generated from the OpenAPI specification.

### Rules

-   Never hand-edit `web/src/types/api.ts`.
-   Never create duplicate interfaces for API responses that already
    have generated types.
-   When the API contract changes, regenerate the OpenAPI artifacts
    before finishing the task.
-   Mapping API DTOs into a frontend model is allowed when the frontend
    has a genuinely different domain concept.

Generated types eliminate contract drift; they do not eliminate the need
for deliberate domain modeling.

## Enforcement

- `scripts/verify/openapi-drift.sh` — regenerates the spec/client and fails on drift.
- `scripts/adr/guards/adr-045.sh` — enforces this decision.
