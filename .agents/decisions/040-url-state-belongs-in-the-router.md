# ADR-040: URL state belongs in the router
State that should survive navigation, be shareable, or be represented by
a URL belongs in routing/search parameters.

Examples:

-   Pagination
-   Filters
-   Search queries
-   Selected season
-   Sort order

Do not mirror URL state into `useState` without a concrete reason.
