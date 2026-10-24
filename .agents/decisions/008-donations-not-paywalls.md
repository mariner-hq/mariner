---
id: 008
title: "Donations, not paywalls"
status: accepted
area: process
date: 2026-10-04
enforced_by:
  - scripts/adr/guards/adr-008.sh
---

# ADR-008: Donations, not paywalls

## Rule

No feature ever sits behind a paywall in the core project. A donations
link (GitHub Sponsors or Open Collective -- pick one before Phase 1 ships)
is the only monetization surface. This is a product-philosophy
constraint, not a style preference.

## Enforcement

- `scripts/adr/guards/adr-008.sh` — enforces this decision.
