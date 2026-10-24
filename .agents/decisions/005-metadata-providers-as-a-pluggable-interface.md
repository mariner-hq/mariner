---
id: 005
title: "Metadata providers as a pluggable interface"
status: amended
area: backend
date: 2026-10-04
enforced_by:
  - scripts/adr/guards/adr-005.sh
---

# ADR-005: Metadata providers as a pluggable interface

## Rule

Every metadata source implements one common provider trait in `core`.
New providers are additive; never special-case one provider's shape into
core scan/library logic.

**Amendment (2026-10-04):** the provider traits now live in `mariner-providers`
(`crates/providers/src/traits.rs`); `mariner-core` re-exports them by name.
ADR-073 moved them out of `core`.

## Enforcement

- `scripts/adr/guards/adr-005.sh` — enforces this decision.
