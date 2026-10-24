---
id: 040
title: "URL state belongs in the router"
area: frontend
date: 2026-10-04
status: policy
enforced_by: []
---

# ADR-040: URL state belongs in the router

## Rule

State that should survive navigation, be shareable, or be represented by
a URL belongs in routing/search parameters.

Examples:

-   Pagination
-   Filters
-   Search queries
-   Selected season
-   Sort order

Do not mirror URL state into `useState` without a concrete reason.

## Enforcement

- Not machine-enforced — this is a binding judgment rule (`status: policy`). The strict-professor review skill checks it; there is no CI gate.
