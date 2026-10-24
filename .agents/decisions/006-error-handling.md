---
id: 006
title: "Error handling"
status: amended
area: backend
date: 2026-10-04
enforced_by:
  - scripts/adr/guards/adr-006.sh
---

# ADR-006: Error handling

## Rule

- `core`: `thiserror`-derived error enums per module, no `anyhow`
- `api` / `mariner`: `anyhow` at the boundary, converted to proper HTTP
  error responses in `api`
- No `unwrap()` / `expect()` outside `#[cfg(test)]` code

Every endpoint returns errors through a single `ApiError` enum (in
`crates/api/src/error.rs`) which implements `IntoResponse` to guarantee
a uniform JSON body:

```json
{"code": "not_found", "message": "library not found: movies"}
```

- **4xx (client errors):** expose the full error detail in `message` --
  it's actionable and safe to share.
- **5xx (server errors):** log the full detail server-side, return a
  generic `"internal server error"` message -- never leak SQL strings,
  filesystem paths, or schema details over the wire.
- **No handler invents its own error response.** Every handler returns
  `Result<Json<T>, ApiError>` -- the `#[from]` derives on `ApiError`
  automatically convert `ModelError`, `ProviderError`, `ScanError`,
  `ConfigError` without per-handler mapping code.
- **Compile-time exhaustiveness guard.** Adding a new error variant to
  any mapped type (`ModelError`, etc.) produces a compile-time
  exhaustiveness error in `ApiError::into_response`, catching missing
  mappings before runtime. Trust this -- do not add a wildcard arm.

See `.agents/context.md` for the full HTTP-status-to-error-code mapping
table. The table must be kept in sync with the enum match arms.

**Amendment (2026-10-03):** each leaf crate owns its own `thiserror` error
enum; core maps leaf errors and re-exports the ones `ApiError` converts
(ADR-073). The `ApiError` exhaustiveness guard above is unchanged.

## Enforcement

- `scripts/adr/guards/adr-006.sh` — enforces this decision.
