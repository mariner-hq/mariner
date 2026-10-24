---
id: 007
title: "Licensing -- dual MIT / Apache-2.0"
status: accepted
area: release
date: 2026-10-04
enforced_by:
  - scripts/adr/guards/adr-007.sh
---

# ADR-007: Licensing -- dual MIT / Apache-2.0

## Rule

Standard Rust ecosystem convention. Keeps the project maximally reusable
and signals real open source, not source-available-with-strings.
`LICENSE-MIT` and `LICENSE-APACHE` both live at repo root.

## Enforcement

- `scripts/adr/guards/adr-007.sh` — enforces this decision.
