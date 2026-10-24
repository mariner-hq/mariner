---
id: 027
title: "Services own one business capability"
area: backend
date: 2026-10-04
status: policy
enforced_by: []
---

# ADR-027: Services own one business capability

## Rule

Each service should represent one business capability.

Examples:

- `ScannerService`
- `LibraryService`
- `MetadataService`

Avoid "mega services" that gradually absorb unrelated responsibilities.

If a service begins handling multiple independent capabilities, split it into smaller services before complexity accumulates.

Service boundaries should reflect business concepts rather than implementation details.

## Enforcement

- Not machine-enforced — this is a binding judgment rule (`status: policy`). The strict-professor review skill checks it; there is no CI gate.
