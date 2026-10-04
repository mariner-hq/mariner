# ADR-033: Components have clear responsibilities
Components should be cohesive and primarily concerned with rendering and
user interaction.

### Rules

-   A component should have one clear responsibility.
-   Avoid components that simultaneously contain unrelated data
    fetching, business rules, state management, and large amounts of UI.
-   Complex business logic should be extracted into functions or
    application services.
-   Repeated UI should be extracted when the abstraction is genuinely
    understood.
-   Do not split components merely to satisfy an arbitrary line-count
    threshold.

The objective is cohesion and readability, not a large number of tiny
components.
