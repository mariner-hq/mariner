# ADR-059: Shared abstractions must earn their existence
Do not abstract code merely because it appears twice.

Prefer duplication over an abstraction whose API is not yet understood.

A component, hook, or utility should become shared when:

-   Multiple consumers genuinely need it.
-   The common behavior is understood.
-   The abstraction has a meaningful name and contract.

The existing design-system primitives are intentionally exempt because
they are already established shared infrastructure.
