---
id: 061
title: "Security is enforced server-side"
area: backend
date: 2026-10-04
status: policy
enforced_by: []
---

# ADR-061: Security is enforced server-side

## Rule

The frontend is not a security boundary.

### Rules

-   Never treat frontend validation as authorization.
-   Never place secrets in frontend-accessible code.
-   Never trust client-provided permissions.
-   Safely render untrusted content.
-   Avoid dangerous HTML injection APIs unless explicitly justified.
-   Authentication and authorization remain backend responsibilities.

Frontend checks exist to provide good UX and reduce accidental misuse,
not to enforce trust.

## Enforcement

- Not machine-enforced — this is a binding judgment rule (`status: policy`). The strict-professor review skill checks it; there is no CI gate.
