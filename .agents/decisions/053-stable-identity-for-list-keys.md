# ADR-053: Stable identity for list keys
React list keys must represent stable identity.

Prefer:

``` tsx
items.map(item => <Item key={item.id} />)
```

Avoid array indexes as keys when items can be inserted, removed,
reordered, or otherwise change identity.
