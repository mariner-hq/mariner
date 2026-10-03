# ADR-060: Design-system primitives stay domain-agnostic
Shared UI primitives must not depend on business features.

Examples:

``` text
Button
Dialog
Input
Select
Tooltip
Table
Popover
```

may depend on shared UI infrastructure, but must not know about concepts
such as:

``` text
Library
Movie
Scan
User
Subscription
```

Feature components compose design-system primitives; the dependency does
not run in the opposite direction.
