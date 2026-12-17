# Contributing to Mariner

First off: thank you for considering a contribution. Mariner is a
single-maintainer project that is deliberately opening its doors to
outside contributions for the first time. The guardrails below exist so
that the first external PR lands as smoothly as the hundredth -- they are
the same rules the maintainer follows, written down.

Two things to know before you start:

- **This is a long-term project.** Mariner is built like it will be
  maintained for decades. Reviews will ask "will this still make sense
  in three years?" as often as "does this compile?"
- **Every convention here is real.** This file references existing ADRs
  in [`.agents/decisions/README.md`](.agents/decisions/README.md) by name -- it does not
  restate them. If a rule below links to an ADR, the ADR is the source of
  truth and the rule's intent comes from there.

---

## Table of contents

1. [Before your first PR](#before-your-first-pr)
2. [Licensing](#licensing)
3. [The design-decision (ADR) process](#the-design-decision-adr-process)
4. [Code conventions](#code-conventions)
5. [Tests are mandatory](#tests-are-mandatory)
6. [Documentation must stay in sync](#documentation-must-stay-in-sync)
7. [Config fields -- the anti-drift checklist](#config-fields--the-anti-drift-checklist)
8. [API surface changes](#api-surface-changes)
9. [Verifying your work](#verifying-your-work)
10. [Submitting a pull request](#submitting-a-pull-request)

---

## Before your first PR

1. **Read the task queue** -- the project tracker (project `MAR`) tracks every
   task by its tracker ID. If your change maps to a pending task, say so in
   the PR; if it doesn't, that's fine -- just describe the problem you're
   solving.
3. **Read the architecture decision records** --
   [`.agents/decisions/README.md`](.agents/decisions/README.md). These are binding.
   A PR that contradicts an ADR will be sent back.
4. **Read the living codebase state** -- `.agents/context.md`
   describes what currently exists, what is deferred, and known gotchas.
   It is updated after every task, so it is the most current map of the
   code you'll be touching.
5. **Read `docs/architecture.md`** if your change touches schema,
   scanning, metadata providers, error mapping, config, or data flow. It
   describes the current state you're building on.

## Licensing

Mariner is **dual-licensed MIT / Apache-2.0** (ADR-007):
[`LICENSE-MIT`](LICENSE-MIT) and [`LICENSE-APACHE`](LICENSE-APACHE) both
live at the repo root, and every workspace crate declares
`license = "MIT OR Apache-2.0"` in its `Cargo.toml` (inherited from
`[workspace.package]`).

- **There is no Contributor License Agreement (CLA).** You keep the
  copyright to your contribution and license it to the project under the
  same dual MIT/Apache-2.0 terms. This is a deliberate decision -- a CLA
  is a meaningfully more friction-heavy posture and would only be
  adopted via a deliberate, documented decision.
- By submitting a pull request, you agree that your contribution is
  licensed under the same MIT/Apache-2.0 dual license.

### The ffmpeg / GPL boundary -- read before proposing dependencies

Mariner shells out to external binaries (ffmpeg, ffprobe) but **never
vendors them** into its own artifacts (ADR-029):

- The **single-binary** distribution path requires ffmpeg/ffprobe as a
  separate install and deliberately never bundles them -- a GPL ffmpeg
  build would make the bundle-as-a-whole GPL, incompatible with the
  MIT/Apache-2.0 dual license (ADR-007).
- The **Docker** path bundles Debian's `ffmpeg` package in the image --
  the only "batteries included" path.

Consequence for contributors: **a proposal to add a GPL-licensed
dependency, or to vendor ffmpeg, is a rejected pattern.** Before
proposing any dependency, check its license against the dual MIT /
Apache-2.0 posture, and explain the compatibility in the PR if it is not
obvious.

## The design-decision (ADR) process

Small changes don't need an ADR -- implement them directly. But if your
change is architecturally significant (new crate, new module boundary,
new external dependency, a change to error handling, a schema change
with a migration, a new distribution path, a change to the streaming
pipeline), it needs a written decision **before** the code:

1. **Draft a proposal.** Follow the format of the existing records in
   [`.agents/decisions/README.md`](.agents/decisions/README.md) (number, title, one or
   two sentences of rationale, key consequences). Propose it in the
   issue or PR before writing the implementation.
2. **Wait for agreement.** A single-maintainer project keeps decision
   power with the maintainer -- there is no governance committee (a
   deliberate stance, recorded in the project's decision records and shipped
   history). The maintainer will either accept, counter-propose, or reject.
3. **Land the ADR with the code.** Once agreed, add the ADR file with its
   front-matter (`id`, `title`, `status`, `area`, `date`, `enforced_by`),
   write the rule under `## Rule`, and add the executable guard or test that
   proves it. A rule that cannot be mechanically checked must be marked
   `status: policy` with `enforced_by: []`. Then run
   `python3 scripts/adr/adr.py index --write` to regenerate
   `.agents/decisions/README.md`, never edit that table by hand. The
   implementation must follow the ADR; it is binding for everyone, including
   the maintainer.

## Code conventions

The full conventions live in [`AGENTS.md`](AGENTS.md); the ones a
contributor will hit in their first PR are:

- **Architecture layers (ADR-021, ADR-022, ADR-023, ADR-073).** The
  workspace is `crates/api` (Axum HTTP layer, package `api`), `crates/core`
  (orchestration, package `mariner-core`), `crates/mariner` (binary),
  `crates/mariner-bench` (dev harness), and six leaf crates:
  `crates/types`, `crates/naming`, `crates/providers`, `crates/media`,
  `crates/markers`, `crates/db`. Dependencies point downward only
  (`bin -> api -> core -> leaves -> types`) and the graph is enforced by
  `scripts/check-crate-graph.sh` in `scripts/verify.sh`. Business logic
  lives in services (`crates/core/src/services/`), one capability per
  service (ADR-027). The API crate reaches the database only **through
  services** and `mariner-core`'s explicit re-exports; repository functions
  (`crates/db/src/models/`) are visible to other crates only behind the
  `test-utils` feature for tests (ADR-018).
- **Repository pattern (ADR-014).** Data access is repository functions
  on top of sqlx, organized as `crates/db/src/models/<name>/` facades:
  `model.rs` for data types, `repo.rs` for repository functions, `mod.rs`
  as the facade. No Diesel, no SeaORM.
- **Domain types over primitives (ADR-024).** Entity IDs are newtype
  wrappers (`ItemId`, `LibraryId`, …) from `crates/types/src/domain.rs` --
  never bare `i64` in model/repository/service signatures.
- **Errors (ADR-006).** `thiserror`-derived enums per module in `core`;
  no `anyhow` in `core`. `anyhow` is allowed in `crates/api` but must be
  converted to proper HTTP error responses -- never leaked as a raw 500
  with a debug string.
- **No `unwrap()` / `expect()` outside `#[cfg(test)]` code.** Reach for
  real error handling; if you genuinely can't, explain why in a comment.
- **No `unsafe`** without a comment justifying it and a linked issue.
- **No `.clone()`-to-satisfy-the-borrow-checker** without a comment --
  try references/lifetimes first.
- **Constructors represent invariants (ADR-026).** Creation inputs use
  builders that reject invalid values at construction time.
- **Domain events for side effects (ADR-025).** Side effects that other
  parts of the system react to (scan finished, stream started, metadata
  updated) are published through the `EventBus` -- not fired ad hoc from
  handlers.
- **Blocking work does not run in async handlers (ADR-016).** File I/O,
  subprocesses, and DB work belong in services/tasks, not inline in
  handlers.
- **Anti-fabrication rule.** Never invent a value (API shape, ffmpeg
  flag, metadata provider field, HTTP header, config key) and present it
  as verified. If you cannot find it in real source/docs, write
  `// NOT FOUND -- needs human confirmation` and ask, rather than
  guessing. When copying an external API shape (TMDb, TVDb, MusicBrainz,
  OIDC, …), cite the doc page it came from.

## Tests are mandatory

**ADR-013:** write solid test cases for all happy flows and edge cases,
with proper descriptive titles -- even when a task doesn't explicitly
mention testing. A PR with meaningful new behavior and no tests will be
sent back. (If you believe tests genuinely aren't needed, ask first --
permission is granted rarely.)

Test placement follows the code:

- Unit tests live next to the code they test (`#[cfg(test)] mod tests`
  in the same module, or the model facade's `tests` module).
- Cross-crate tests (e.g. the API crate's handler tests) use the
  `test-utils` feature of `mariner-core` (ADR-018), which re-opens the
  repository layer and pulls in in-memory sqlx migration setup.
- Tests that need real external binaries (ffprobe, ffmpeg) skip
  gracefully when those binaries are absent, so the suite runs on any
  machine.

## Documentation must stay in sync

**ADR-012:** documentation is not an afterthought -- every completed task
must leave all documentation points updated. In practice:

- **`mariner.toml.example`** must reflect every field the `Config`
  struct supports. Adding a config field without updating the example is
  a CI-rejectable miss.
- **`docs/architecture.md`** is the system's stable-shape reference. If
  your change touches schema, scanning, metadata providers, error
  types/status mapping, crate structure, config resolution, data flow,
  or the repository layer, update the corresponding section. The ADR-012
  checklist table names exactly which section covers what. An outdated
  diagram is worse than no diagram. Do **not** append feature-recap
  sections to it (ADR-012 no-bloat rule).
- **`docs/README.md`** is the engineering doc index. Any task that adds or
  moves an engineering doc updates the index in the same change.
- **User-facing documentation** (install, configure, features, API guide,
  roadmap) lives in the separate
  [`mariner-docs`](https://github.com/mariner-hq/mariner-docs) repository.
  Do not add user guides to `docs/` or `README.md`.
- **`.agents/context.md`** is updated after every task with the new
  state, terse and factual.
- **In-code comments** stay short and to the point; other brands and
  services are mentioned in docs (`.md` files), not in code comments,
  unless truly needed.

## Config fields -- the anti-drift checklist

If your PR adds or changes a config field, the checklist from
[`AGENTS.md`](AGENTS.md) applies. It exists because serde silently drops
misplaced TOML keys, and env-var test pollution is a real failure mode:

1. **TOML placement** -- top-level fields (`libraries`, `log_level`, …)
   MUST appear **before** the first `[section]` header in
   `mariner.toml.example`; fields that belong in a section
   (`[server]`, `[database]`, `[providers]`, …) MUST go inside it.
2. **Env-var cleanup list** -- every `MARINER_…` env var read by
   `apply_env_overrides()` in `crates/core/src/config/` MUST be added
   to the `MARINER_ENV_VARS` constant, which test helpers use to
   save/restore state. Missing entries cause env vars to bleed between
   parallel tests.
3. **Test coverage** -- the `test_example_toml_structure` test in
   `config/tests.rs` must be updated or extended to prove the new field lands
   in the correct struct field through the TOML parser, not just via
   env-var override.

(Provider-related config keys belong in the `[providers]` section -- see
the provider-gateway notes.)

## API surface changes

Mariner's `/api/v1` is documented in the compile-time OpenAPI spec
(utoipa) and consumed by third-party clients (ADR-028).

- **Additive-only within `/api/v1`** -- new endpoints, new optional
  response fields, and new query parameters are fine without a version
  bump. Removing or changing the meaning of an existing field is a
  breaking change requiring a new version prefix.
- **Breaking-change gate** -- CI compares the base branch's
  `openapi/spec.json` with the PR's spec using `oasdiff` and fails on
  definite breaking changes (`ERR`) and undecidable ones (`WARN`). Run it
  locally with `oasdiff` v1.46.0 installed:
  `bash scripts/verify/openapi-breaking.sh --base=origin/main`. The only
  override for an intentional break is the `api-breaking-change` label on
  the GitHub PR; the job still prints the findings but exits successfully.
  Use the label only alongside a new version prefix or migration path.
- Every new/changed endpoint must be registered in the `ApiDoc` (utoipa)
  spec with the correct tag order, and DTOs must be registered too
  (ADR-028).
- Response DTOs live in dedicated `dto` modules (ADR-017) and are
  constructed via constructors, not manual struct literals in handlers
  (ADR-019).
- Streaming/range-request handling goes through tower middleware, not
  hand-rolled per-endpoint logic.

## Verifying your work

Run these before opening a PR -- every one of them is run in review:

```bash
bash scripts/verify.sh          # change-scoped, runs independent gates in parallel
bash scripts/verify.sh --all    # every gate (release / cross-cutting changes)
bash scripts/verify.sh --only=rust-test,web-lint
```

The gates are separate scripts you can run alone:

- `scripts/verify/rust-check.sh`, `cargo check --workspace` + production-mode `cargo check -p api`
- `scripts/verify/rust-fmt.sh`, `cargo fmt --all -- --check`
- `scripts/verify/rust-clippy.sh`, `cargo clippy --workspace --all-targets -- -D warnings`
- `scripts/verify/rust-test.sh`, `cargo test --workspace` (the fallback runner)
- `scripts/verify/rust-nextest.sh`, `cargo nextest run --workspace` + `cargo test --workspace --doc`; `verify.sh` picks it automatically when `cargo-nextest` is installed
- `scripts/verify/guards.sh`, ADR format/index/guards
- `scripts/verify/crate-graph.sh`, the ADR-073 edge table
- `scripts/verify/web-{typecheck,lint,test,build}.sh`, the web gates
- `scripts/verify/openapi-drift.sh`, regenerates the spec/client and fails on drift
- `scripts/verify/openapi-breaking.sh`, diffs the spec against the base ref and fails on breaking `oasdiff` ERR/WARN findings (PR label `api-breaking-change` overrides in CI)
- `scripts/verify/rust-coverage.sh` / `web-coverage.sh`, run the tests and enforce the coverage floors (used by `--all` and CI; the plain test gates are scoped/local). The Rust coverage gate drives nextest when it is installed, so the suite runs once; doc-tests run separately because nextest cannot run them.

Scheduled, non-gating depth checks live outside `verify.sh`: Miri on the
pure-Rust crates (`.github/workflows/miri.yml`, pinned nightly) and criterion
micro-benchmarks (`.github/workflows/benchmarks.yml`, report-only). Neither
blocks a pull request. See [docs/testing.md](docs/testing.md) for the crate
matrix, exclusions, and the baseline format.

CI runs each gate as its own job. Every job calls these same scripts, so a
green local run and a green CI run mean the same thing.

For a second opinion against the conventions, the maintainer also runs
a convention review pass. If you have access to one, run it too; it
reviews your diff strictly against AGENTS.md and the ADRs.

## Submitting a pull request

1. Use the [pull request template](.github/PULL_REQUEST_TEMPLATE.md).
2. Reference the tracker ID if one exists.
3. Keep PRs focused: one logical change per PR, with tests and docs in
   the same PR.
4. Check the appropriate boxes in the template -- if you're unsure
   whether a checklist item applies, leave it unchecked and say so.
5. Be patient and gracious in review. The maintainer reviews every
   change against the full ADR list; "no" on a design point is about the
   architecture, not about you.

---

*Built by one mariner, for the rest of us -- and now, if you're reading this, by you too. Thank you.*
