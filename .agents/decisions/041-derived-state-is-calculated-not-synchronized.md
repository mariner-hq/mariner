# ADR-041: Derived state is calculated, not synchronized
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
