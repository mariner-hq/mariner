# Out of 0.1.0

> Public record of conscious deferrals from the 0.1.0 release. A deferral is a decision, not an
> accident: it needs a reason, an owner, and a date. The production-excellence plan
> (`docs/plans/production-excellence.md`) is the backend/reliability half of the 0.1.0 gate; the
> items below are outside that program or explicitly conditional.

| Item | Why it is out | Owner | Decided |
|---|---|---|---|
| **MAR-166** — onboarding journey polish | Web/UI polish; the production-excellence program is backend-only. Must land separately before 0.1.0. | TBD | 2026-11-29 |
| **Web half of MAR-147** — per-feature hook split, SearchPage dialog, comment/doc sweep | Backend half (BrowseService split, typed smart-playlist, browse/collection indexes) is in the program; the web half is not. | TBD | 2026-11-29 |
| **Plugin/extension implementation** (MAR-130) | The plan only researches/reports the seam (`docs/architecture/plugin-seam-research.md`); the separate plugin SDK effort owns design and implementation. ADR-100 is left free for it. | TBD | 2026-11-29 |
| **Jellyfin compatibility adapter (C1)** | **Reverted by decision:** no Jellyfin gateway/compat layer in 0.1.0. A future import/migration flow is a separate effort. The only retained artifact is the comparison doc. | TBD | 2026-11-29 |
| **MAR-170** — Clients | Native/client strategy is a future effort; no adapter is claimed. | TBD | 2026-11-29 |

## Backlog by default

Every other Lane 1–5 task in `.agents/tasks/TASKS.md` is **0.2.0 by default** unless the
production-excellence plan explicitly claims it (§13.1 of the plan). This file records only the
conscious decisions above; it is not a re-listing of the backlog.

## Parked decisions (revisit)

These are design decisions we consciously deferred, not product features. Revisit before the
0.1.0 API freeze if the answer changes the public surface.

| Decision | Current state | Options to evaluate | Owner | Parked |
|---|---|---|---|---|
| **Event transport: SSE vs WebSocket / tRPC / JSON-RPC** | **Decided (ADR-106):** SSE remains the server→client transport; `/api/v1/events` is viewer-scoped with server-side `EventAudience` filtering, so non-admin party presence works again. WebSocket is not adopted for 0.1.0; an additive gateway is only justified when a feature needs client→server realtime. tRPC/JSON-RPC are not transports and do not fit the Rust/OpenAPI stack. | — (settled) | TBD | 2026-11-30 |

## No date-driven drop list

There is no target date and no cut order (solo operator; see plan §17.6). A non-blocker is
recorded here when it is consciously deferred, with a reason/owner/date. Blockers still stop the
tag; nothing is cut just because a calendar moved.
