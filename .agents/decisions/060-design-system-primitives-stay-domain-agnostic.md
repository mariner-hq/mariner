---
id: 060
title: "Design-system primitives stay domain-agnostic"
area: frontend
date: 2026-10-04
status: policy
enforced_by: []
---

# ADR-060: Design-system primitives stay domain-agnostic

## Rule

Shared UI primitives must not depend on business features.

Examples:

``` text
Button
Dialog
Input
Select
Tooltip
Table
Popover
```

may depend on shared UI infrastructure, but must not know about concepts
such as:

``` text
Library
Movie
Scan
User
Subscription
```

Feature components compose design-system primitives; the dependency does
not run in the opposite direction.

## Enforcement

- Not machine-enforced — this is a binding judgment rule (`status: policy`). The strict-professor review skill checks it; there is no CI gate.
