# ADR-075: Code organisation — boundaries, decomposition, grouping

The workspace has hit the same organisational failure at three scales, and
fixed each in isolation: one crate absorbed every concern (crate scale, ADR-073);
single files grew to 5–6k lines owning several responsibilities (module scale,
the `write_actor`/`enrichment`/`party` God modules); and directories accumulated
dozens of unrelated files with no grouping (directory scale, `services/` and
`routes/`). Each time the fix was the same shape — carve along responsibility
seams and never change a public path — but nothing stated the shape once, so the
next contributor could grow the next God module. ADR-021 (direction), ADR-023
(encapsulation), ADR-027 (one capability per service) give the principles;
ADR-073 enumerates the crate edges. None of them sets the concrete, continuous
rule across scales that stops the trap from recurring. This ADR does.

## The rule

**Organise code by dependency direction and bounded context; decompose any unit
that owns more than one responsibility; never let a reorganisation change a
public path.** This single rule applies at all three scales below.

## Scale 1 — crate boundaries (unchanged, now under one roof)

ADR-073 remains authoritative for the workspace graph: the explicit,
machine-checked edge table (`bin -> api -> core -> leaves -> types`; leaves
disjoint), the `mariner-types` kernel, the `sqlx`-feature rule, the per-crate
`test-utils`, and the earning-a-crate bar. `scripts/check-crate-graph.sh`
enforces it. Nothing here relaxes ADR-073.

## Scale 2 — grouping within a crate (directories are bounded contexts)

- Top-level modules group into **bounded-context directories** named for the
  domain they serve. The living examples are `core::services` and `api::routes`
  split into `media/`, `catalog/`, `identity/`, `ops/`, `social/`, and `core`'s
  `config/`, `events/`, `profile/`, `system/`.
- Each directory has a thin `mod.rs` that declares its children — nothing more.
  It is a table of contents, not a place for logic.
- A flat directory may hold only single-file modules that share no domain. When
  a flat directory passes ~10 modules, or two or more clusters are visible,
  group it.
- **Path stability is part of the rule.** The parent module re-exports the
  directory's children under their historical flat names
  (`pub use media::{hls, stream, ...};`, `pub use events::subscribers as
  event_subscribers;`) so regrouping is a pure move: **no call site changes.**
  Removing an alias is a deliberate, separately-recorded decision.

## Scale 3 — decomposition within a module (kill the God module)

- A module that owns **more than one responsibility**, or exceeds **~1,000
  lines of non-test code**, MUST become a directory of cohesive submodules.
  The threshold is a trigger to *look*, not a licence to split arbitrarily:
  carve along responsibility seams, never by line count.
- Standard shape (the shape used for `enrichment/`, `party/`, `write_actor/`,
  the media-item `repo/`, and `config/`):

  ```text
  foo/
  ├── mod.rs          façade: module doc, wiring, re-exports
  ├── service.rs      the orchestration / use-case half
  ├── model.rs        plain data types
  ├── error.rs        thiserror enum
  ├── registry.rs     shared state container (rooms, settings, …)
  ├── actor.rs        concurrency owner
  ├── pool.rs / queue.rs   worker pools and queues
  └── tests.rs        the module's tests, moved with it
  ```

  Only the files a module actually needs; the names above are the vocabulary,
  not a checklist. `mod.rs` stays a façade; internals are private or
  `pub(super)`, widened only for the tests that exercise them.
- **Façade rule.** As at directory scale, the public path is preserved with
  re-exports. A split is a pure move.

## Naming and shared code

- Modules are named for their **responsibility**. `utils`, `helpers`, `common`,
  and `misc` are not names for a decomposition unit — they hide ownership and
  invite the next God module.
- Shared functions live with their owner (ADR-073 rule 11). A genuinely
  cross-cutting helper must earn its existence per ADR-059; "it is used twice"
  is not a home.

## Tests

- A module's unit tests live in the module (`tests.rs` submodule) and move with
  it — a decomposition never strands its tests.
- Cross-crate test infrastructure stays on the `test-utils` feature (ADR-018).

## Enforcement and review

- **Crate scale** is machine-checked: `scripts/check-crate-graph.sh` (wired into
  `scripts/verify.sh` and CI) rejects any edge outside ADR-073's table.
- **Module and directory scale** are review gates, not linters: a
  non-test module approaching or past ~1,000 lines, a `mod.rs` that grows logic,
  a new `utils.rs`, or a public path that changed as a side effect of a move are
  all causes to stop and apply this ADR. There is no line-count CI because the
  trigger is judgement (a 900-line cohesive state machine is fine; a 400-line
  module juggling three concerns is not).

## Consequences

- The next God module is named before it is written: the shape it must take is
  recorded, and the reviewer knows what to ask for.
- Regrouping and splitting cost nothing at the call site, so they stay cheap and
  get done instead of deferred.
- `mariner-subtitles` (ADR-073 amendment) and any future crate slot into a rule
  that already exists, rather than a fresh debate.
