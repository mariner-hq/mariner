---
id: 047
title: "Async UI states are explicit"
area: frontend
date: 2026-10-04
status: policy
enforced_by: []
---

# ADR-047: Async UI states are explicit

## Rule

Asynchronous features must intentionally handle the states relevant to
their behavior.

At minimum, consider:

``` text
loading
success
empty
error
```

Where relevant, also model:

``` text
saving
deleting
refreshing
permission denied
offline
```

Do not let `undefined` or incidental rendering behavior become the
application's implicit state machine.

Shared primitives such as `Skeleton`, `EmptyState`, `ErrorState`, and
`RouteFallback` should be reused where they fit.

## Enforcement

- Not machine-enforced — this is a binding judgment rule (`status: policy`). The strict-professor review skill checks it; there is no CI gate.
