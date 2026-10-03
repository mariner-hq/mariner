# ADR-045: Generated API types are the source of truth
Backend API contracts are generated from the OpenAPI specification.

### Rules

-   Never hand-edit `web/src/types/api.ts`.
-   Never create duplicate interfaces for API responses that already
    have generated types.
-   When the API contract changes, regenerate the OpenAPI artifacts
    before finishing the task.
-   Mapping API DTOs into a frontend model is allowed when the frontend
    has a genuinely different domain concept.

Generated types eliminate contract drift; they do not eliminate the need
for deliberate domain modeling.
