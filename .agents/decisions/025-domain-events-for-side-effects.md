---
id: 025
title: "Domain events for side effects"
area: backend
date: 2026-10-04
status: policy
enforced_by: []
---

# ADR-025: Domain events for side effects

## Rule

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

## Enforcement

- Not machine-enforced — this is a binding judgment rule (`status: policy`). The strict-professor review skill checks it; there is no CI gate.
