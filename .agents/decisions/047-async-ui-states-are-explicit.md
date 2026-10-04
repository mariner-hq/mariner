# ADR-047: Async UI states are explicit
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
