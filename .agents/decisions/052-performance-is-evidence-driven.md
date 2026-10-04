# ADR-052: Performance is evidence-driven
Prefer simple React code until there is evidence that optimization is
needed.

### Rules

-   Do not add `useMemo` or `useCallback` reflexively.
-   Do not introduce global state to solve speculative rendering
    problems.
-   Measure expensive rendering or computation before optimizing it.
-   Use code splitting for genuinely heavy application areas.
-   Large collections should use an appropriate rendering strategy when
    their size warrants it.

Performance work should improve a measured bottleneck, not satisfy a
theoretical checklist.
