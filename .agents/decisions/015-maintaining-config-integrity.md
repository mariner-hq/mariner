---
id: 015
title: "Maintaining config integrity"
status: accepted
area: backend
date: 2026-10-04
enforced_by:
  - scripts/adr/guards/adr-015.sh
---

# ADR-015: Maintaining config integrity

## Rule

When creating, updating, or removing any config, carefully check and
update every reference to that config across context.md, all crates,
and documentation -- in-code comments and documentation files alike.
This includes all code, test cases, config templates, etc.

Start by searching for existing use cases of current config keys, and then ensure
that the updates (addition, alteration, or deletion) reflects in all places.

## Enforcement

- `scripts/adr/guards/adr-015.sh` — enforces this decision.
