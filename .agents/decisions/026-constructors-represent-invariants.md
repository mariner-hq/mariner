---
id: 026
title: "Constructors represent invariants"
area: backend
date: 2026-10-04
status: policy
enforced_by: []
---

# ADR-026: Constructors represent invariants

## Rule

Constructors exist to guarantee valid domain objects.

When creating complex objects:

- Simple types may expose `new()`.
- Types with many optional fields should expose a builder.
- Invalid objects must not be constructible.

Never expose public mutable fields simply to make construction easier.

The compiler should enforce domain invariants wherever practical.

## Enforcement

- Not machine-enforced — this is a binding judgment rule (`status: policy`). The strict-professor review skill checks it; there is no CI gate.
