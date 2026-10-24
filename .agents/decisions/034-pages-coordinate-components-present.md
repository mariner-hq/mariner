---
id: 034
title: "Pages coordinate; components present"
status: accepted
area: frontend
date: 2026-10-04
enforced_by:
  - scripts/adr/guards/adr-034.sh
---

# ADR-034: Pages coordinate; components present

## Rule

Pages are responsible for composing a feature and connecting it to
application state.

Presentational components should receive the data they need through
props.

Preferred:

``` tsx
function LibraryPage() {
    const library = useLibrary();

    return <LibraryView library={library} />;
}
```

### Rules

-   Pages may call feature hooks.
-   Reusable presentational components should not fetch arbitrary
    application data themselves.
-   Components should not contain transport-specific API calls.
-   Business rules should not be hidden inside JSX.
-   Extract logic when doing so makes ownership or testing clearer.

This is a guideline, not a ban on all data-aware components. A component
may own data access when that data is intrinsically part of that
component's responsibility.

## Enforcement

- `scripts/adr/guards/adr-034.sh` — enforces this decision.
