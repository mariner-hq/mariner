---
id: 055
title: "Test behavior, not implementation"
area: frontend
date: 2026-10-04
status: policy
enforced_by: []
---

# ADR-055: Test behavior, not implementation

## Rule

Tests should provide confidence in observable behavior and important
contracts.

### Rules

-   Prefer React Testing Library and user-facing behavior assertions.
-   Avoid testing React internals.
-   Avoid tests that merely assert implementation details such as
    specific state setter calls.
-   Unit test pure business logic directly.
-   Integration-test meaningful feature boundaries.
-   End-to-end test critical user journeys when appropriate.

Coverage percentage is not itself a quality target.

## Enforcement

- Not machine-enforced — this is a binding judgment rule (`status: policy`). The strict-professor review skill checks it; there is no CI gate.
