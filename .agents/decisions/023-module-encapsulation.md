---
id: 023
title: "Module encapsulation"
area: backend
date: 2026-10-04
status: policy
enforced_by: []
---

# ADR-023: Module encapsulation

## Rule

Every module exposes a minimal public API.

A module should have one obvious entry point, while implementation details remain private.

Example:

```text
scanner/
├── mod.rs
├── service.rs
├── hashing.rs
├── metadata.rs
└── walker.rs
```

External modules import only:

```rust
scanner::ScannerService
```

Implementation modules should not become part of the project's public API.

This reduces coupling and makes future refactoring significantly easier.

**Amendment (2026-10-03):** the `pub(crate)` repository mechanism is
replaced. Repos are `pub` inside `mariner-db`; the crate graph
(`scripts/check-crate-graph.sh`) plus core's explicit type-level `pub use`
list and the `boot` guard is the enforcement (ADR-073).

**Amendment (2026-10-04):** the concrete trigger for "split this module" —
more than one responsibility, or ~1,000 non-test lines — and the required
submodule shape and façade/path-stability rule are set by ADR-075.

## Enforcement

- Not machine-enforced — this is a binding judgment rule (`status: policy`). The strict-professor review skill checks it; there is no CI gate.
