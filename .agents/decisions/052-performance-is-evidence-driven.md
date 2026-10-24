---
id: 052
title: "Performance is evidence-driven"
area: frontend
date: 2026-10-04
status: policy
enforced_by: []
---

# ADR-052: Performance is evidence-driven

## Rule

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

## Enforcement

- Not machine-enforced — this is a binding judgment rule (`status: policy`). The strict-professor review skill checks it; there is no CI gate.
