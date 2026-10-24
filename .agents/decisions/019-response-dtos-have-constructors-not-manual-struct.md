---
id: 019
title: "Response DTOs have constructors, not manual struct literals in handlers"
status: accepted
area: api
date: 2026-10-04
enforced_by:
  - scripts/adr/guards/adr-019.sh
---

# ADR-019: Response DTOs have constructors, not manual struct literals in handlers

## Rule

Every API response DTO in `crates/api/src/routes/dto.rs` that is built
from domain types must expose a named constructor (e.g. `from_item`,
`from_library`) that takes references to the domain types and produces
the DTO. Handlers call these constructors -- they never hand-roll the
struct literal field by field.

This prevents three problems:

1. **Duplicate mapping** -- the same DTO built in two endpoints diverges
   because one handler maps a field differently than the other.
2. **Schema drift** -- adding a field to a DTO silently misses one of the
   three call sites that build it manually.
3. **Handler bloat** -- a 20-line struct literal buried inside a handler
   obscures the actual request/response flow.

### Constructor shape

- Lives on the DTO struct in `dto.rs` -- never in a handler module.
- Takes domain types by reference (no ownership transfer unless
  necessary).
- Accepts any cross-cutting data that isn't strictly a domain field
  (e.g. `item_count` for `LibraryResponse`) as a separate parameter.
- Is a plain synchronous function -- no async, no DB access. If the
  constructor genuinely needs an async call, that logic stays in the
  handler (or a route-module helper like `item_with_metadata`) and the
  constructor is called with the already-resolved data.

New DTOs added in future tasks must follow this pattern from their first
commit -- do not treat it as a refactor to do later.

## Enforcement

- `scripts/adr/guards/adr-019.sh` — enforces this decision.
