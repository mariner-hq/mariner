# ADR-043: User intent is handled by events
User actions belong in event handlers.

Examples:

-   Clicks
-   Form submission
-   Keyboard actions
-   Drag/drop
-   Explicit user commands

Prefer:

``` tsx
onClick={handleDelete}
```

over setting an intermediate flag and waiting for an effect to observe
it.

Event handlers may invoke mutations and application services, but
complex behavior should be delegated rather than embedded in JSX.
