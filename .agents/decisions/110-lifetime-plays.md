---
id: 110
title: "Lifetime plays are independent of current playback progress"
status: accepted
area: backend
date: 2026-12-28
enforced_by:
  - crates/db/src/models/playback_state/tests.rs
  - crates/core/src/services/media/playback.rs
  - crates/core/src/services/social/party/tests.rs
  - crates/db/tests/upgrade_fixtures.rs
---

# ADR-110: Lifetime plays are independent of current playback progress

## Rule

No playback action decreases a viewer's play count for an item. The shared
write actor increments `playback_state.play_count` once per transition into
completion, including an explicit replay coalesced to completion. Duplicate
ends, retries, restarts and resets do not increment it. Reset clears current
progress and completion; reads return null, and no watched or resume surface
may infer progress from lifetime history. `playback_sync` owns only revision
and retry authority.

Credit duration when a play is counted, never from a later position update.
Aggregate seconds by playback identity and UTC month so changes of duration
and later completions cannot move earlier credit. Upgrade all positive counts,
including in-progress rewatches, using the last known duration and month.
`playback_watch_months.playback_id` cascades under ADR-074: each aggregate
exists only for the lifetime of the parent viewer/item pair.

## Enforcement

SQLite rejects counter decreases and credits duration in the same statement.
Repository, service, party and released-database fixture tests exercise reset,
restart, duplicate delivery, monthly attribution, rewatch and forward upgrade.
