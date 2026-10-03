# ADR-058: Side effects have explicit ownership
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
