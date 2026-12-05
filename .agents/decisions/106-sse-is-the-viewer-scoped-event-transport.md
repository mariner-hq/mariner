---
id: 106
title: "SSE is the viewer-scoped event transport"
status: accepted
area: backend
date: 2026-11-30
enforced_by:
  - crates/core/src/events/mod.rs
  - crates/core/src/events/subscribers/serialization.rs
  - crates/api/src/routes/ops/events.rs
---

# ADR-106: SSE is the viewer-scoped event transport

## Rule

1. Server-to-client realtime uses SSE. `/api/v1/events` is viewer-scoped:
   every `EventEnvelope` carries an `EventAudience` and the server filters it
   per connection. The default audience is `Admin` (deny by default).
2. Events are invalidation **hints**, not durable state. Clients must refetch
   the authoritative REST snapshot on every connect/reconnect; lost hints cost
   latency, not correctness. `Last-Event-ID` replay is not part of the 0.1.0
   contract.
3. Party room state stays on the membership-scoped per-party channel
   (`/api/v1/parties/{id}/events`). That connection is the seat's liveness
   signal; never multiplex it into a generic stream without replacing the
   presence/grace semantics.
4. Party presence hints (`party.created` / `party.ended`) are
   `Authenticated`-audience and omit the item id; the grant-filtered REST list
   is the only source of item identity.
5. The generated `DomainEventName` / `PartyEventName` / `PresenceEventName`
   OpenAPI unions are the authoritative event-name lists. Clients and the web
   labels map consume them rather than maintaining parallel string arrays.
   Presence hints have their own union because they are not room-channel
   events.
6. tRPC and JSON-RPC are not event transports and are not adopted. WebSocket
   is not a replacement; a future additive gateway requires a new ADR and must
   reuse the envelope/audience contract.

## Enforcement

- `crates/core/src/events/mod.rs` — audience/envelope visibility tests.
- `crates/core/src/events/subscribers/serialization.rs` — every known event
  serializes and is registered in `DomainEventName`.
- `crates/api/src/routes/ops/events.rs` — non-admin receives public events and
  never admin-only events.
- the [realtime events reference](https://github.com/mariner-hq/mariner-docs/blob/main/docs/reference/events.md) — the client-facing reconnect/snapshot and platform
  contract.

## Consequences

- Non-admin presence works without restoring the old global-event leak.
- Native clients have a documented SSE contract and a polling fallback; no
  server-wide transport migration is needed for TVs, mobiles, or consoles.
- A genuinely bidirectional feature still needs a new transport decision; this
  ADR does not claim SSE is sufficient for that.
- The party presence payload is intentionally less informative than the old
  one; clients must use the grant-filtered list for item identity.

## Amendments

- 2026-11-30 — initial decision: viewer-scoped SSE, audience filtering,
  generated event names, no tRPC/JSON-RPC, WebSocket additive-only.
- 2026-12-02 — add per-account SSE quota and `PresenceEventName`; reconnect
  observers fire after a gap, with a bounded give-up path.
