---
id: 024
title: "Domain-specific types over primitives"
area: backend
date: 2026-10-04
status: policy
enforced_by: []
---

# ADR-024: Domain-specific types over primitives

## Rule

Avoid primitive obsession.

Whenever a primitive has domain meaning, represent it with its own type.

Prefer:

```rust
LibraryId
ItemId
LibraryPath
ProviderId
```

instead of:

```rust
String
Uuid
PathBuf
```

when the semantic meaning matters.

This allows the compiler to prevent entire classes of bugs by making invalid states unrepresentable.

## Enforcement

- Not machine-enforced — this is a binding judgment rule (`status: policy`). The strict-professor review skill checks it; there is no CI gate.
