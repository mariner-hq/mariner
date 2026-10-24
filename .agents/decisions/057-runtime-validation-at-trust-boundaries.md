---
id: 057
title: "Runtime validation at trust boundaries"
area: frontend
date: 2026-10-04
status: policy
enforced_by: []
---

# ADR-057: Runtime validation at trust boundaries

## Rule

TypeScript types do not validate runtime data.

Data crossing an untrusted or external boundary must be validated when
correctness or security depends on its shape.

Relevant boundaries include:

-   API responses.
-   URL parameters.
-   Local storage.
-   User input.
-   External integrations.
-   Configuration.

Do not use type assertions as a substitute for runtime validation at
important trust boundaries.

## Enforcement

- Not machine-enforced — this is a binding judgment rule (`status: policy`). The strict-professor review skill checks it; there is no CI gate.
