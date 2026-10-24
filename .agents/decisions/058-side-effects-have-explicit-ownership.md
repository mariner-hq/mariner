---
id: 058
title: "Side effects have explicit ownership"
area: frontend
date: 2026-10-04
status: policy
enforced_by: []
---

# ADR-058: Side effects have explicit ownership

## Rule

Every side effect should have an obvious owner.

Examples:

``` text
API mutation       → data/application layer
localStorage       → persistence abstraction
WebSocket/SSE      → subscription layer
analytics          → analytics boundary
navigation         → routing/application layer
DOM manipulation   → component/effect boundary
```

Avoid scattering unrelated imperative behavior through components.

## Enforcement

- Not machine-enforced — this is a binding judgment rule (`status: policy`). The strict-professor review skill checks it; there is no CI gate.
