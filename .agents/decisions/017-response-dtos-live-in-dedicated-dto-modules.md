---
id: 017
title: "Response DTOs live in dedicated `dto` modules"
status: accepted
area: api
date: 2026-10-04
enforced_by:
  - scripts/adr/guards/adr-017.sh
---

# ADR-017: Response DTOs live in dedicated `dto` modules

## Rule

Every API response type (`LibraryResponse`, `ItemResponse`,
`PaginatedItemsResponse`, etc.) is defined in a `dto.rs` module under
`crates/api/src/routes/` -- flat for now, per-group subdirectories as the
route surface grows. Handlers import DTOs from the `dto` module, never
from each other's handler modules.

This keeps wire-format types decoupled from handler logic and avoids
cross-module re-imports guarded by `#[allow(unused_imports)]` (which
silence real dead-import warnings and mask utoipa macro hygiene changes).

When a new endpoint returns a DTO that already exists, import it from
`dto` -- do not duplicate the struct or re-import through another handler
module.

## Enforcement

- `scripts/adr/guards/adr-017.sh` — enforces this decision.
