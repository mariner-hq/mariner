---
id: 000
title: "Toolchain convention"
status: accepted
area: process
date: 2026-10-04
enforced_by:
  - scripts/adr/guards/adr-000.sh
---

# ADR-000: Toolchain convention

## Rule

Cargo only, stable channel. No nightly features without a new ADR.
Run `cargo fmt --all` before every commit.

## Enforcement

- `scripts/adr/guards/adr-000.sh` — enforces this decision.
