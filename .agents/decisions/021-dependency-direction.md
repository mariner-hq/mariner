# ADR-021: Dependency direction
Dependencies always point inward.

The workspace follows a strict dependency hierarchy:

```text
┌─────────────┐
│     API     │
└──────┬──────┘
       │
┌──────▼──────┐
│ Application │
│  Services   │
└──────┬──────┘
       │
┌──────▼──────┐
│   Domain    │
│    Core     │
└──────┬──────┘
       │
┌──────▼──────┐
│Repositories │
│ / Providers │
└─────────────┘
```

Rules:

- Outer layers may depend on inner layers.
- Inner layers must never depend on outer layers.
- `core` must not depend on HTTP, Axum, DTOs, or transport-specific types.
- API response/request DTOs never appear in `core`.
- Business logic must remain reusable outside HTTP (CLI, tests, future gRPC, etc.).

Any exception requires a dedicated ADR.
