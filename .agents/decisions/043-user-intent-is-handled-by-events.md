---
id: 043
title: "User intent is handled by events"
area: frontend
date: 2026-10-04
status: policy
enforced_by: []
---

# ADR-043: User intent is handled by events

## Rule

User actions belong in event handlers.

Examples:

-   Clicks
-   Form submission
-   Keyboard actions
-   Drag/drop
-   Explicit user commands

Prefer:

``` tsx
onClick={handleDelete}
```

over setting an intermediate flag and waiting for an effect to observe
it.

Event handlers may invoke mutations and application services, but
complex behavior should be delegated rather than embedded in JSX.

## Enforcement

- Not machine-enforced — this is a binding judgment rule (`status: policy`). The strict-professor review skill checks it; there is no CI gate.
