---
id: 037
title: "Hooks encapsulate reusable React behavior"
area: frontend
date: 2026-10-04
status: policy
enforced_by: []
---

# ADR-037: Hooks encapsulate reusable React behavior

## Rule

Custom hooks are the default mechanism for reusable React-specific
behavior.

### Rules

-   Hooks may own data access, subscriptions, reusable interaction
    behavior, and derived UI state.
-   Hooks should expose a small, intentional API.
-   Hooks must not contain presentation.
-   Domain logic that does not require React belongs in ordinary
    functions or services.
-   Do not create a hook merely to move arbitrary code out of a
    component.

A hook should represent a meaningful capability, not simply be a wrapper
around one line of code.

## Enforcement

- Not machine-enforced — this is a binding judgment rule (`status: policy`). The strict-professor review skill checks it; there is no CI gate.
