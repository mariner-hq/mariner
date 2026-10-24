---
id: 054
title: "Async operations must be lifecycle-safe"
area: frontend
date: 2026-10-04
status: policy
enforced_by: []
---

# ADR-054: Async operations must be lifecycle-safe

## Rule

Asynchronous operations must account for stale or obsolete work.

### Rules

-   Prevent stale responses from overwriting newer state.
-   Cancel or ignore obsolete requests where appropriate.
-   Define concurrency behavior for mutations that can overlap.
-   Prefer the existing data-fetching abstractions when they already
    provide request lifecycle handling.

Do not build custom async lifecycle infrastructure without a concrete
problem to solve.

## Enforcement

- Not machine-enforced — this is a binding judgment rule (`status: policy`). The strict-professor review skill checks it; there is no CI gate.
