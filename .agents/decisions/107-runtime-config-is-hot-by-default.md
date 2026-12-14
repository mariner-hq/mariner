---
id: 107
title: "Runtime config is hot by default"
status: policy
area: backend
date: 2026-12-14
enforced_by: []
---

# ADR-107: Runtime config is hot by default

## Rule

1. A runtime-editable setting is hot (`hot: true`) unless applying it needs a
   process restart. Restart-required settings document the concrete reason on
   the registry entry (`logging.format` rebuilds the subscriber, pool sizes are
   fixed at spawn), not "built at startup" as a default assumption.
2. Settings responses derive `restart_required` from the registry (`!hot`);
   the web copy mirrors that value instead of claiming a restart independently.
3. A hot side effect owns its runtime swap: it re-uses the same builder as
   boot, swaps only the narrow handle the service reads (`GatewayHandle`, not
   the whole service), validates input that can fail before swapping, and keeps
   the working state when validation rejects it.
4. Applying a reset follows the same path as applying a set, with the restored
   effective value.
5. Hooks registered on `ConfigStore` hold weak references to the store so the
   store and its hooks cannot form a reference cycle.

## Enforcement

- Not machine-enforced - this is a binding judgment rule (`status: policy`).
  The strict-professor review skill checks it; there is no CI gate.

## Consequences

- New settings start hot when a runtime path exists; making one restart-only
  is an explicit, explained decision.
- Hot rebuilds share the boot builder and preserve in-flight work on the
  previous snapshot.
