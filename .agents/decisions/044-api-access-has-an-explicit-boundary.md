# ADR-044: API access has an explicit boundary
Components must not contain raw API transport logic.

### Rules

-   Do not call raw `fetch()` against application endpoints from
    components.
-   Do not hand-write API response interfaces when generated API types
    exist.
-   HTTP-specific configuration belongs in the API/client layer.
-   Feature hooks consume the structured client.
-   API DTOs should not leak transport concerns unnecessarily into
    presentation code.

The current structured client (`lib/client.ts`) is the preferred
application API surface.
