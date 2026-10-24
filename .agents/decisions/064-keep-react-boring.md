---
id: 064
title: "Keep React boring"
status: accepted
area: frontend
date: 2026-10-04
enforced_by:
  - scripts/adr/guards/adr-064.sh
---

# ADR-064: Keep React boring

## Rule

The frontend should favor explicit, understandable React over clever
abstractions.

Avoid:

-   Application-specific mini-frameworks.
-   Deep hook chains with unclear ownership.
-   Generic abstractions without real consumers.
-   State machines where ordinary state is sufficient.
-   Memoization without evidence.
-   Architecture introduced solely for theoretical future requirements.

When two approaches provide comparable correctness and maintainability,
choose the simpler one.

The ADRs are guardrails, not a substitute for engineering judgment.

## Enforcement

- `scripts/adr/guards/adr-064.sh` — enforces this decision.
