# ADR-024: Domain-specific types over primitives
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
