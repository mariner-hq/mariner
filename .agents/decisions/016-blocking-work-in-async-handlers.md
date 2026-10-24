---
id: 016
title: "Blocking work in async handlers"
status: accepted
area: backend
date: 2026-10-04
enforced_by:
  - scripts/adr/guards/adr-016.sh
---

# ADR-016: Blocking work in async handlers

## Rule

Any handler that performs blocking work (filesystem I/O, CPU-bound
computation, synchronous library calls) must wrap it in
`tokio::task::spawn_blocking`. A direct synchronous call inside an `async`
handler stalls that async worker thread for *every* concurrent request, not
just the one that issued the call -- degrading the entire server under load.

- **File I/O:** use `tokio::fs` where available; if `std::fs` is the only
  option, wrap the call in `spawn_blocking`.
- **CPU-bound work:** any computation expected to take >1ms (hashing,
  transcoding, image processing) must go through `spawn_blocking` or be
  structured as an async stream.
- **Synchronous library calls:** any library whose public API is
  synchronous (e.g. most XML parsers, image codecs) must be called inside
  `spawn_blocking`.
- **Runtime health test:** every change that introduces a new blocking
  call must include or extend a concurrency test asserting that two
  blocking requests plus one instant request complete in less wall time
  than two sequential blocking calls would take (the pattern established
  in MAR-013's
  `blocking_handler_does_not_stall_concurrent_requests`).
- **No escape hatch.** There is no exception for "it's just a tiny
  sleep/read/lock." Every blocking call in the async runtime creates a
  cumulative stall. Use `spawn_blocking` unconditionally.

## Enforcement

- `scripts/adr/guards/adr-016.sh` — enforces this decision.
