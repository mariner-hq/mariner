---
id: 022
title: "Business logic belongs in services"
status: accepted
area: backend
date: 2026-10-04
enforced_by:
  - scripts/adr/guards/adr-022.sh
---

# ADR-022: Business logic belongs in services

## Rule

HTTP handlers coordinate requests; they do not implement business logic.

Responsibilities are split as follows:

- **Handlers**
  - Validate and deserialize requests.
  - Invoke exactly one application service where practical.
  - Convert service results into DTOs.
  - Never coordinate multiple repositories.

- **Application Services**
  - Implement use cases.
  - Coordinate repositories and providers.
  - Enforce business rules.
  - Own transactions.

- **Repositories**
  - Persist and retrieve data.
  - Never contain business decisions.

- **WriteActor (single-writer exception)**
  - Owns the *mechanical* write-side rules for multi-table atomic commands
    (`EnrichItem`, `ProbeItem`, `ScaffoldTvHierarchy`): name normalization,
    dedup, and find-or-insert of linkage rows (shows/seasons/artists/albums/
    genres/people). These rules live in the actor — not a service — because
    they must run inside the single write transaction to stay atomic. The
    higher-level business decisions (what metadata to write, `needs_review`,
    provider selection, rate limiting) stay in the enrichment/probe services,
    which build the typed `WriteCommand` payload.

If a handler begins orchestrating multiple repositories or providers, that logic belongs in a service.

## Enforcement

- `scripts/adr/guards/adr-022.sh` — enforces this decision.
