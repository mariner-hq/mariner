---
id: 036
title: "Props are intentional APIs"
area: frontend
date: 2026-10-04
status: policy
enforced_by: []
---

# ADR-036: Props are intentional APIs

## Rule

A component's props are its public contract.

### Rules

-   Pass the smallest meaningful data surface a component needs.
-   Prefer domain-specific prop names over generic `data`, `config`, or
    `value` when intent matters.
-   Avoid passing entire domain objects when only a small subset is
    required.
-   Avoid optional-prop combinations that permit invalid states.
-   Use explicit types for mutually exclusive states.
-   Do not expose implementation details merely for convenience.

## Enforcement

- Not machine-enforced — this is a binding judgment rule (`status: policy`). The strict-professor review skill checks it; there is no CI gate.
