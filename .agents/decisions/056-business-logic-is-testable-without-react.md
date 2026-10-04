# ADR-056: Business logic is testable without React
Logic that does not fundamentally require React should be implemented
independently of React.

This makes it:

-   Easier to test.
-   Easier to reuse.
-   Easier to reason about.
-   Less coupled to rendering.

Do not create hooks solely to make ordinary business logic callable from
components.
