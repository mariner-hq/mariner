# Architecture Decisions

## ADR-000: Toolchain convention
Cargo only, stable channel. No nightly features without a new ADR.
Run `cargo fmt --all` before every commit.

## ADR-001: Workspace structure
Cargo workspace, three crates:
  crates/core    — package `mariner-core`, scanning, metadata, library domain model
  crates/api     — Axum HTTP layer, streaming, OpenAPI
  crates/mariner — binary crate, wires everything into one executable
Single binary output is the north star — `cargo build --release` at the
workspace root must produce one runnable artifact. Nothing gets a second
binary target without a new ADR.

> **Naming note**: The `crates/core` directory's *package* name is
> `mariner-core`, not `core`. A crate named `core` shadows Rust's standard
> `::core` library in doc-test compilation and breaks macros that generate
> absolute paths like `::core::fmt::...` (e.g. `thiserror`). Always refer to
> this crate as `mariner-core` in dependency declarations.


## ADR-002: Web framework — Axum
Chosen over Actix-web for tighter tokio/tower integration (needed for
streaming middleware and range-request handling) and a smaller macro
surface area to reason about. Revisit only via a new ADR, not ad hoc
inside a task.

## ADR-003: Database — SQLite via sqlx
- Metadata store: SQLite (single-file, matches the single-binary /
  low-footprint goal)
- Query layer: sqlx, compile-time checked queries where the query is static
- Migrations: sqlx-cli migrations in `migrations/`, applied on startup
- No ORM (Diesel, SeaORM) — sqlx's macro-checked raw SQL keeps `core`
  lightweight and avoids introducing a second query DSL

## ADR-004: Direct-play-first scope
Phase 1 ships headless scanning + direct play only. No transcoding, no
hardware acceleration, no Live TV/DVR. Do not scope-creep a task into
Phase 2 territory without updating `.agent/tasks.md` first.

## ADR-005: Metadata providers as a pluggable interface
Every metadata source implements one common provider trait in `core`.
New providers are additive; never special-case one provider's shape into
core scan/library logic.

## ADR-006: Error handling
- `core`: `thiserror`-derived error enums per module, no `anyhow`
- `api` / `mariner`: `anyhow` at the boundary, converted to proper HTTP
  error responses in `api`
- No `unwrap()` / `expect()` outside `#[cfg(test)]` code

## ADR-007: Licensing — dual MIT / Apache-2.0
Standard Rust ecosystem convention. Keeps the project maximally reusable
and signals real open source, not source-available-with-strings.
`LICENSE-MIT` and `LICENSE-APACHE` both live at repo root.

## ADR-008: Donations, not paywalls
No feature ever sits behind a paywall in the core project. A donations
link (GitHub Sponsors or Open Collective — pick one before Phase 1 ships)
is the only monetization surface. This is a product-philosophy
constraint, not a style preference.

## ADR-009: Benchmarking discipline
Every scanning / perf-sensitive task must be checked against the north
star numbers (sub-3s scan of 10k files, ~20MB idle RAM) before being
marked done. Record results in `docs/benchmarks.md`, not just in commit
messages.

## ADR-010: Model provider
DeepSeek via an OpenAI-compatible endpoint. `deepseek-v4-flash` is the
default model for routine tasks; `deepseek-v4-pro` is reserved for
architecturally tricky work (streaming protocol design, the transcoding
pipeline, subtitle sync logic). The model choice is a local convention,
not a hard dependency — swap the endpoint and model name in whatever
tool you use to interact with the project.

## ADR-011: Human-in-the-loop
Don't ever do critical actions without getting an explicit confirmation.
Such actions include (and are not limited to):
- Manipulating data (database, caching server, etc.)
- Accessing prod (via SSH or such)
- Committing code to the repository

## ADR-012: Documentation
Keep in-code comments short and to the point without losing context. It
is acceptable to write longer in-code comments if needed, but prefer
shorter versions of descriptions. Refrain from mentioning other brands
(tools and services) unless 100% necessary — even then, mention them in
docs (`.md` files), not in-code comments, unless truly needed.

Later on, all written comments will be used to generate our docs, so
we must ensure that upon completing any task, we do a quick check that
all documentation points are updated (rust files, and markdown files).

## ADR-013: Testing is mandatory
Even when a task doesn't strictly mention testing, write solid test cases
for all happy flows and edge cases with proper titles — unless there's a
strong reason tests aren't needed, in which case request permission to
drop them and only do so once approved.

## ADR-014: Repository pattern on top of sqlx
No ORM (ADR-003 stands), but no raw `sqlx::query!`/`sqlx::query_as!`
calls scattered outside `crates/core/src/models/` either. Every table
gets exactly one module in `crates/core/src/models/` (e.g.
`models/library.rs`) that owns both the struct definition *and* every
typed async function that touches that table — insert, find-by-x,
update, etc. — each built on `sqlx::query_as!` for compile-time
verification. Callers (scanner, API handlers, admin tools, anything)
call these repository functions; they never write SQL directly, and
never reach into another table's module to hand-roll a query themselves.

This exists so that the business rules already embedded in a table's
queries — e.g. the `ON DELETE RESTRICT` decision and the no-silent-
metadata-overwrite design from MAR-003 — live in exactly one place and
are inherited automatically by every future caller, instead of being
re-implemented (and potentially re-broken) differently by each new
task that touches the table. Apply this from the very first model
module onward — do not treat it as a refactor to do later.

## ADR-015: Maintining config integrity
Open creating, updating, or removing any of our config, we need to carefully
check and update every single reference to those config, between context.md,
all the crates, and the documentations, being in-code comments, or documentation files.
This includes all the codebase, test cases, config templates, etc..

Start by searching for existing use cases of current config keys, and then ensure
that the updates (addition, alteration, or deletion) reflects in all places.
