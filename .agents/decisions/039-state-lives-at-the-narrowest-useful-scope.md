---
id: 039
title: "State lives at the narrowest useful scope"
area: frontend
date: 2026-10-04
status: policy
enforced_by: []
---

# ADR-039: State lives at the narrowest useful scope

## Rule

State should have one obvious owner.

Use this preference order:

1.  Derived value
2.  Local component state
3.  Feature-level state
4.  Context for genuinely cross-cutting state
5.  Global state only when explicitly justified

### Rules

-   Do not introduce global state for convenience.
-   Do not store values that can be derived.
-   Do not duplicate the same state in multiple stores.
-   Context is not a replacement for server-state management.
-   A new global state library requires a separate architectural
    decision.

## Enforcement

- Not machine-enforced — this is a binding judgment rule (`status: policy`). The strict-professor review skill checks it; there is no CI gate.
