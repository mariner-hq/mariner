---
id: 053
title: "Stable identity for list keys"
area: frontend
date: 2026-10-04
status: accepted
enforced_by:
  - scripts/adr/guards/adr-053.sh
---

# ADR-053: Stable identity for list keys

## Rule

React list keys must represent stable identity.

Prefer:

``` tsx
items.map(item => <Item key={item.id} />)
```

Avoid array indexes as keys when items can be inserted, removed,
reordered, or otherwise change identity.

## Enforcement

- `scripts/adr/guards/adr-053.sh` — verifies stable list keys rules are wired; `scripts/verify/web-lint.sh` — list keys must be stable (react/jsx-key, react/no-array-index-key).
