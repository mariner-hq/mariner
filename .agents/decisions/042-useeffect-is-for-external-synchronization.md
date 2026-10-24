---
id: 042
title: "useEffect is for external synchronization"
area: frontend
date: 2026-10-04
status: policy
enforced_by: []
---

# ADR-042: useEffect is for external synchronization

## Rule

`useEffect` should primarily synchronize React with systems outside
React.

Good uses include:

-   Browser APIs
-   Subscriptions
-   Timers
-   Imperative third-party libraries
-   External resources whose lifecycle follows the component

Do not use an effect merely to:

-   Derive state.
-   Respond to a user event.
-   Synchronize two pieces of React state.
-   Trigger work that belongs naturally in an event handler.

Every effect should have a clear reason why the work cannot simply
happen during rendering or in response to the event that caused it.

## Enforcement

- Not machine-enforced — this is a binding judgment rule (`status: policy`). The strict-professor review skill checks it; there is no CI gate.
