---
id: 041
title: "Derived state is calculated, not synchronized"
area: frontend
date: 2026-10-04
status: policy
enforced_by: []
---

# ADR-041: Derived state is calculated, not synchronized

## Rule

If a value can be deterministically derived from props or existing
state, calculate it.

Prefer:

``` tsx
const visibleItems = items.filter(isVisible);
```

over storing `visibleItems` separately and synchronizing it with an
effect.

### Rules

-   Avoid redundant sources of truth.
-   Do not use effects to synchronize values that can be calculated
    during render.
-   Use memoization only when it provides a real benefit.

## Enforcement

- Not machine-enforced — this is a binding judgment rule (`status: policy`). The strict-professor review skill checks it; there is no CI gate.
