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

Every endpoint returns errors through a single `ApiError` enum (in
`crates/api/src/error.rs`) which implements `IntoResponse` to guarantee
a uniform JSON body:

```json
{"code": "not_found", "message": "library not found: movies"}
```

- **4xx (client errors):** expose the full error detail in `message` —
  it's actionable and safe to share.
- **5xx (server errors):** log the full detail server-side, return a
  generic `"internal server error"` message — never leak SQL strings,
  filesystem paths, or schema details over the wire.
- **No handler invents its own error response.** Every handler returns
  `Result<Json<T>, ApiError>` — the `#[from]` derives on `ApiError`
  automatically convert `ModelError`, `ProviderError`, `ScanError`,
  `ConfigError` without per-handler mapping code.
- **Compile-time exhaustiveness guard.** Adding a new error variant to
  any mapped type (`ModelError`, etc.) produces a compile-time
  exhaustiveness error in `ApiError::into_response`, catching missing
  mappings before runtime. Trust this — do not add a wildcard arm.

See `.agent/context.md` for the full HTTP-status-to-error-code mapping
table. The table must be kept in sync with the enum match arms.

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

### `docs/architecture.md` must stay in sync

`docs/architecture.md` is the living architecture reference — it contains
ERDs, sequence diagrams, data-flow diagrams, and layer descriptions that
reflect the **current** state of the system. Any task that touches one of
these areas must update the corresponding diagram or section:

| If your task changes… | Update this in `docs/architecture.md` |
|---|---|
| Database schema (migration) | §3 Entity Relationship Diagram |
| Scanner behaviour or phases | §7 Scanner Architecture |
| Metadata provider trait or a provider impl | §6 Metadata Provider Architecture |
| Error types, status-code mapping, or `ApiError` | §9 Error Architecture |
| Crate dependencies or workspace structure | §2 Crate Architecture |
| Config fields, env vars, or precedence rules | §8 Configuration Resolution |
| Data flow between layers | §4 Metadata Resolution Flow or §5 Request Lifecycle |
| Deferred gaps are closed or new ones introduced | §11 Current Gaps |
| Repository function signatures or module structure | §10 Repository Pattern |

This is not optional — an outdated diagram is worse than no diagram.
Treat it the same way you treat `mariner.toml.example`: if the real
system changed, the doc must change with it.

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

## ADR-016: Blocking work in async handlers

Any handler that performs blocking work (filesystem I/O, CPU-bound
computation, synchronous library calls) must wrap it in
`tokio::task::spawn_blocking`. A direct synchronous call inside an `async`
handler stalls that async worker thread for *every* concurrent request, not
just the one that issued the call — degrading the entire server under load.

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

## ADR-017: Response DTOs live in dedicated `dto` modules

Every API response type (`LibraryResponse`, `ItemResponse`,
`PaginatedItemsResponse`, etc.) is defined in a `dto.rs` module under
`crates/api/src/routes/` — flat for now, per-group subdirectories as the
route surface grows. Handlers import DTOs from the `dto` module, never
from each other's handler modules.

This keeps wire-format types decoupled from handler logic and avoids
cross-module re-imports guarded by `#[allow(unused_imports)]` (which
silence real dead-import warnings and mask utoipa macro hygiene changes).

When a new endpoint returns a DTO that already exists, import it from
`dto` — do not duplicate the struct or re-import through another handler
module.

## ADR-018: Cross-crate test infrastructure via `test-utils` feature

When crate A needs access to crate B's test helpers (in-memory DB pool,
clock stubs, factory functions), crate B gates those helpers behind a
`test-utils` feature:

```toml
[features]
test-utils = ["sqlx/migrate", "sqlx/macros"]
```

And wraps the module:

```rust
#[cfg(any(test, feature = "test-utils"))]
pub mod test_support;
```

Crate A enables it in `[dev-dependencies]` only — never in
`[dependencies]` — so production builds never compile test code:

```toml
[dev-dependencies]
mariner-core = { path = "../core", features = ["test-utils"] }
```

This is the single sanctioned pattern for cross-crate test sharing in
this workspace. Do not invent a second mechanism (e.g. a separate
`test-utils` crate, `#[cfg(test)]` re-exports in `lib.rs`, or a build
script that copies helpers).

## ADR-019: Response DTOs have constructors, not manual struct literals in handlers

Every API response DTO in `crates/api/src/routes/dto.rs` that is built
from domain types must expose a named constructor (e.g. `from_item`,
`from_library`) that takes references to the domain types and produces
the DTO. Handlers call these constructors — they never hand-roll the
struct literal field by field.

This prevents three problems:

1. **Duplicate mapping** — the same DTO built in two endpoints diverges
   because one handler maps a field differently than the other.
2. **Schema drift** — adding a field to a DTO silently misses one of the
   three call sites that build it manually.
3. **Handler bloat** — a 20-line struct literal buried inside a handler
   obscures the actual request/response flow.

### Constructor shape

- Lives on the DTO struct in `dto.rs` — never in a handler module.
- Takes domain types by reference (no ownership transfer unless
  necessary).
- Accepts any cross-cutting data that isn't strictly a domain field
  (e.g. `item_count` for `LibraryResponse`) as a separate parameter.
- Is a plain synchronous function — no async, no DB access. If the
  constructor genuinely needs an async call, that logic stays in the
  handler (or a route-module helper like `item_with_metadata`) and the
  constructor is called with the already-resolved data.

New DTOs added in future tasks must follow this pattern from their first
commit — do not treat it as a refactor to do later.

## ADR-020: No method should exceed two parameters

To ensure our code base is easy to understand and extend, every method
must have at max 2 parameters, if for any reason there is a need to introduce
a third parameter, then the method should start accepting a struct/interfact/type
and all call sites must adapt.

This applies to existing methods and all new methods introduced to the codebase.

In case there is a need to have a method with more than 2 parameters, an explicit
approval from the human is needed, and the change is later documented as a comment
on top of the method's signature to avoid reverting it by later changes.
