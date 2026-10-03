# ADR-062: Dependencies require justification
Prefer the existing stack over adding another dependency.

Before adding a dependency, ask:

-   Does the existing stack already solve this?
-   Does the dependency materially reduce complexity?
-   Is it maintained?
-   Does it introduce meaningful bundle or runtime cost?
-   Does it create architectural coupling?

Do not add a library for trivial functionality that can be implemented
clearly with the existing stack.
