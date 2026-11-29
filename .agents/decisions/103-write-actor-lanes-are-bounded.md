---
id: 103
title: "Write-actor lanes are bounded and producers await"
status: accepted
area: backend
date: 2026-11-29
enforced_by:
  - crates/db/src/write_actor/tests.rs
---

# ADR-103: Write-actor lanes are bounded and producers await

## Rule

1. The write actor has exactly two lanes: **high** (user-initiated work a
   request is waiting on) and **low** (scan, enrichment, probe, trickplay,
   cleanup). The actor drains high before low.
2. Both lanes are **bounded** (`HIGH_PRIORITY_CAPACITY` / `LOW_PRIORITY_CAPACITY`
   in `crates/db/src/write_actor/mod.rs`). There is no unbounded write channel
   on the application path.
3. Producers **await** the send. A full lane applies backpressure; it never
   grows memory without bound and never silently drops a write.
4. Shutdown cancels the lane sends and lets the actor drain the already-queued
   batch before the process checkpoints the WAL.
5. Keyed idempotent writes (for example playback progress) may be coalesced
   later; that is an optimization, not a substitute for the bound. No
   spill-to-disk queue.

## Enforcement

- `crates/db/src/write_actor/tests.rs` — `write_actor_lanes_are_bounded` proves
  both lanes report finite capacity; `shutdown_stops_the_actor_and_rejects_new_sends`
  proves the send side stops.
- Review: any new channel on the write path must declare its bound and owner
  (the production-excellence plan §2 item 8).

## Consequences

- A scan/enrichment burst waits instead of consuming memory; interactive writes
  stay ahead of it.
- A stopped actor rejects writes instead of hanging a caller forever.
- Coalescing keyed writes remains a follow-up; without it, duplicate progress
  writes still occupy queue slots but cannot grow unbounded.
