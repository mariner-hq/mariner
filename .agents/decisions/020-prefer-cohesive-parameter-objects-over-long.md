---
id: 020
title: "Prefer cohesive parameter objects over long parameter lists"
area: backend
date: 2026-10-04
status: policy
enforced_by: []
---

# ADR-020: Prefer cohesive parameter objects over long parameter lists

## Rule

Function signatures should communicate intent.

When multiple parameters naturally belong to a single concept, represent that concept as its own type instead of passing a growing list of primitives.

Prefer:

```rust
service.create_library(CreateLibraryRequest {
    name,
    path,
    provider,
});
```

over:

```rust
service.create_library(name, path, provider);
```

when those values collectively represent one business concept.

### Guidelines

- Zero to three parameters is generally acceptable when each parameter has a distinct responsibility.
- If a function grows beyond three parameters, evaluate whether a cohesive domain type or options struct better represents the inputs.
- Do not introduce "parameter bag" structs solely to reduce parameter count. Every new type should model a meaningful concept in the domain.
- Prefer domain-specific types (`LibraryId`, `LibraryPath`, `ScanOptions`) over generic primitives (`String`, `PathBuf`, `bool`) whenever practical.

The goal is not to minimize parameter count--it is to maximize readability, type safety, and maintainability.

## Enforcement

- Not machine-enforced — this is a binding judgment rule (`status: policy`). The strict-professor review skill checks it; there is no CI gate.
