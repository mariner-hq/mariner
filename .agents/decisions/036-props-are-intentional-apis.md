# ADR-036: Props are intentional APIs
A component's props are its public contract.

### Rules

-   Pass the smallest meaningful data surface a component needs.
-   Prefer domain-specific prop names over generic `data`, `config`, or
    `value` when intent matters.
-   Avoid passing entire domain objects when only a small subset is
    required.
-   Avoid optional-prop combinations that permit invalid states.
-   Use explicit types for mutually exclusive states.
-   Do not expose implementation details merely for convenience.
