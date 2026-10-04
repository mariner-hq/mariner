# ADR-055: Test behavior, not implementation
Tests should provide confidence in observable behavior and important
contracts.

### Rules

-   Prefer React Testing Library and user-facing behavior assertions.
-   Avoid testing React internals.
-   Avoid tests that merely assert implementation details such as
    specific state setter calls.
-   Unit test pure business logic directly.
-   Integration-test meaningful feature boundaries.
-   End-to-end test critical user journeys when appropriate.

Coverage percentage is not itself a quality target.
