---
id: 038
title: "Server state and client state are different"
area: frontend
date: 2026-10-04
status: policy
enforced_by: []
---

# ADR-038: Server state and client state are different

## Rule

Server state is data whose authoritative source is external to the UI.
Client state is owned by the application.

### Server state

Examples:

-   Libraries
-   Media
-   Users
-   Metadata
-   API responses

### Client state

Examples:

-   Modal visibility
-   Selected tab
-   Form drafts
-   Temporary UI state
-   Local preferences

### Rules

-   TanStack Query owns server-state caching, synchronization, and
    request lifecycle.
-   Do not copy server state into React state unless the copy
    intentionally represents a different concept, such as an editable
    draft.
-   Do not use a global client store as a second server cache.
-   Keep ephemeral UI state local whenever practical.

## Enforcement

- Not machine-enforced — this is a binding judgment rule (`status: policy`). The strict-professor review skill checks it; there is no CI gate.
