---
id: 059
title: "Shared abstractions must earn their existence"
area: process
date: 2026-10-04
status: policy
enforced_by: []
---

# ADR-059: Shared abstractions must earn their existence

## Rule

Do not abstract code merely because it appears twice.

Prefer duplication over an abstraction whose API is not yet understood.

A component, hook, or utility should become shared when:

-   Multiple consumers genuinely need it.
-   The common behavior is understood.
-   The abstraction has a meaningful name and contract.

The existing design-system primitives are intentionally exempt because
they are already established shared infrastructure.

## Enforcement

- Not machine-enforced — this is a binding judgment rule (`status: policy`). The strict-professor review skill checks it; there is no CI gate.
