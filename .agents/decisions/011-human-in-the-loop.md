---
id: 011
title: "Human-in-the-loop"
area: process
date: 2026-10-04
status: policy
enforced_by: []
---

# ADR-011: Human-in-the-loop

## Rule

Don't ever do critical actions without getting an explicit confirmation.
Such actions include (and are not limited to):
- Manipulating data (database, caching server, etc.)
- Accessing prod (via SSH or such)
- Committing code to the repository

**Amendment (2026-10-03):** citations that used this ADR for FK delete
policy or log-retention windows were wrong -- this ADR is only about
confirmation before critical actions. That data-lifecycle policy now lives
in ADR-074.

## Enforcement

- Not machine-enforced — this is a binding judgment rule (`status: policy`). The strict-professor review skill checks it; there is no CI gate.
