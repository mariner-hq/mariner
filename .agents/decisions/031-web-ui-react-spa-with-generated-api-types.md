---
id: 031
title: "Web UI --- React SPA with generated API types"
status: amended
area: frontend
date: 2026-10-04
enforced_by:
  - scripts/verify/openapi-drift.sh
  - scripts/adr/guards/adr-031.sh
---

# ADR-031: Web UI --- React SPA with generated API types

## Rule

The web UI is a React SPA under `web/`, built with Vite and served by
the Mariner binary in production.

### Decisions

-   React + React DOM + Vite.
-   Strict TypeScript.
-   ESLint and Vitest are mandatory quality gates.
-   The backend OpenAPI specification is the source of truth for API
    types.
-   `openapi-typescript` generates `web/src/types/api.ts`.
-   Generated files are never hand-edited.
-   Authentication uses the existing httpOnly session cookie.
    Client-side auth tokens are prohibited.
-   Real-time updates use the existing SSE endpoint.
-   TanStack Query owns server-state caching and synchronization.
-   TanStack Router owns application routing and URL search state.
-   Tailwind is the styling system and the existing design-system
    primitives are preferred over introducing another UI system.

### API generation

A backend change affecting the API contract must regenerate:

``` text
openapi/spec.json
web/src/types/api.ts
```

before the change is considered complete.

## Enforcement

- `scripts/verify/openapi-drift.sh` — regenerates the spec/client and fails on drift.
- `scripts/adr/guards/adr-031.sh` — enforces this decision.

## Amendments

- 2026-12-16 — the built SPA loads a public render-blocking
  `/api/v1/locale/boot.js` before its module, exposing the server default locale,
  `Accept-Language`, and the profile's `interface.language`; the web app resolves
  the locale, updates `<html lang dir>`, and renders shipped bundles for `en`,
  `fr`, `de`, `ar` (RTL), `es`, and `pt`.
