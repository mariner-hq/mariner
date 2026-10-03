# ADR-026: Constructors represent invariants
Constructors exist to guarantee valid domain objects.

When creating complex objects:

- Simple types may expose `new()`.
- Types with many optional fields should expose a builder.
- Invalid objects must not be constructible.

Never expose public mutable fields simply to make construction easier.

The compiler should enforce domain invariants wherever practical.
