# ADR-054: Async operations must be lifecycle-safe
Asynchronous operations must account for stale or obsolete work.

### Rules

-   Prevent stale responses from overwriting newer state.
-   Cancel or ignore obsolete requests where appropriate.
-   Define concurrency behavior for mutations that can overlap.
-   Prefer the existing data-fetching abstractions when they already
    provide request lifecycle handling.

Do not build custom async lifecycle infrastructure without a concrete
problem to solve.
