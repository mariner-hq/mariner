---
id: 056
title: "Business logic is testable without React"
area: frontend
date: 2026-10-04
status: policy
enforced_by: []
---

# ADR-056: Business logic is testable without React

## Rule

Logic that does not fundamentally require React should be implemented
independently of React.

This makes it:

-   Easier to test.
-   Easier to reuse.
-   Easier to reason about.
-   Less coupled to rendering.

Do not create hooks solely to make ordinary business logic callable from
components.

## Enforcement

- Not machine-enforced — this is a binding judgment rule (`status: policy`). The strict-professor review skill checks it; there is no CI gate.
