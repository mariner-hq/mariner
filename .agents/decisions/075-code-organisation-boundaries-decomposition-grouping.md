---
id: 075
title: "Code organisation — boundaries, decomposition, grouping"
status: accepted
area: process
date: 2026-10-04
enforced_by:
  - scripts/adr/guards/adr-075.sh
---

# ADR-075: Code organisation — boundaries, decomposition, grouping

## Rule

**Organise by dependency direction and bounded context; decompose any unit
that owns more than one responsibility; never change a public path to do it.**
The same rule holds at all three scales.

### Scale 1 — crates

ADR-073 is authoritative: `bin -> api -> core -> leaves -> types`, explicit
edge table, machine-checked by `scripts/check-crate-graph.sh`. Nothing here
relaxes it.

### Scale 2 — directories are bounded contexts

- Top-level modules group into domain directories (`services/{media,catalog,
  identity,ops,social}`, `routes/{...}`, core's `config/`, `events/`,
  `profile/`, `system/`).
- Each directory has a thin `mod.rs` that only declares children — never logic.
- A flat directory may hold only unrelated single-file modules. Past ~10
  modules, or when two clusters appear, group it.
- **Path stability:** the parent re-exports children under their historical
  flat names so regrouping is a pure move; no call site changes. Removing an
  alias is a separate, recorded decision.

### Scale 3 — decompose God modules

- A module owning **more than one responsibility**, or over **~1,000 non-test
  lines**, MUST become a directory of cohesive submodules. The threshold is a
  trigger to look, not a licence to split by line count.
- Standard shape (as used by `enrichment/`, `party/`, `write_actor/`, the
  media-item `repo/`, `config/`):

```text
foo/
├── mod.rs     façade: docs, wiring, re-exports
├── service.rs orchestration / use cases
├── model.rs   plain data
├── error.rs   thiserror enum
├── registry.rs shared state
├── actor.rs   concurrency owner
├── pool.rs / queue.rs workers
└── tests.rs   the module's tests, moved with it
```

Only the files a module needs; the names are vocabulary, not a checklist.
Internals are private or `pub(super)`, widened only for tests. `mod.rs` stays
a façade.

### Naming and shared code

- Name modules for their responsibility. `utils`, `helpers`, `common`, `misc`
  are banned — they hide ownership and invite the next God module.
- Shared functions live with their owner (ADR-073 rule 11). A cross-cutting
  helper must earn its existence (ADR-059); "used twice" is not a home.
- Unit tests live in the module's `tests.rs` and move with it. Cross-crate test
  infrastructure stays on `test-utils` (ADR-018).

### Enforcement

- Crate scale is machine-checked by `scripts/adr/guards/adr-073.sh`.
- Module/directory scale is a review gate: a `mod.rs` growing logic, a new
  `utils.rs`, a non-test module past ~1,000 lines, or a public path changed by
  a move is a stop-and-fix. No line-count CI: the trigger is judgement (a
  cohesive 900-line state machine is fine; a 400-line three-concern module is
  not).

## Consequences

- The shape a new module must take is recorded before it is written.
- Regrouping/splitting stays cheap at the call site, so it gets done.
- New crates slot into an existing rule instead of a fresh debate.

## Enforcement

- `scripts/adr/guards/adr-075.sh` — no `utils`/`helpers`/`common` modules, no
  crate aliases, and a module-size ratchet (`module-size-allowlist.txt`):
  no new file over ~1,000 non-test lines, and stale allowlist entries fail.
