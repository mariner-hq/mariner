# ADR-025: Domain events for side effects
Business actions should emit domain events instead of directly coordinating unrelated concerns.

Example:

```text
Library scanned
        │
        ▼
LibraryScanned event
        │
        ├── Update search index
        ├── Refresh cache
        ├── Notify websocket clients
        ├── Publish metrics
        └── Write audit log
```

This keeps use cases focused while allowing new behaviors to be added without modifying existing business logic.

Events should describe facts that already happened, not commands.
